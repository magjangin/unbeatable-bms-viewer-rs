//! 형식 정보가 없는 자료를 칸 순서대로 읽는다. 어긋난 길이를 만나면 오류를 돌려줘 엉뚱한 값을 쓰지 않게 한다.

pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    big_endian: bool,
}

macro_rules! number {
    ($name:ident, $type:ty) => {
        #[allow(dead_code)]
        pub fn $name(&mut self) -> Result<$type, String> {
            let bytes = self
                .take(size_of::<$type>())?
                .try_into()
                .unwrap_or_default();
            Ok(if self.big_endian {
                <$type>::from_be_bytes(bytes)
            } else {
                <$type>::from_le_bytes(bytes)
            })
        }
    };
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            big_endian: false,
        }
    }

    pub fn big_endian(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            big_endian: true,
        }
    }

    number!(u8, u8);
    number!(u16, u16);
    number!(u32, u32);
    number!(u64, u64);
    number!(i32, i32);
    number!(i64, i64);

    pub fn position(&self) -> usize {
        self.at
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(count)
            .filter(|end| *end <= self.data.len())
            .ok_or("자료가 중간에 끝났습니다.")?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    pub fn skip(&mut self, count: usize) -> Result<(), String> {
        self.take(count).map(|_| ())
    }

    pub fn align(&mut self, size: usize) {
        self.at = self.at.next_multiple_of(size).min(self.data.len());
    }

    /// 배열 길이. 한 칸이 적어도 `item_size`바이트이므로 남은 자료보다 길 수 없다.
    pub fn count(&mut self, item_size: usize) -> Result<usize, String> {
        let count = self.i32()?;
        usize::try_from(count)
            .ok()
            .filter(|n| {
                n.checked_mul(item_size)
                    .is_some_and(|size| size <= self.data.len() - self.at)
            })
            .ok_or_else(|| format!("개수가 이상합니다: {count}"))
    }

    /// 길이가 앞에 있는 문자열. 뒤는 4바이트에 맞춰져 있다.
    pub fn text(&mut self) -> Result<String, String> {
        let length = self.count(1)?;
        let text = String::from_utf8_lossy(self.take(length)?).into_owned();
        self.align(4);
        Ok(text)
    }

    /// 0으로 끝나는 문자열
    pub fn cstring(&mut self) -> Result<String, String> {
        let length = self.data[self.at..]
            .iter()
            .position(|b| *b == 0)
            .ok_or("문자열이 끝나지 않습니다.")?;
        let text = String::from_utf8_lossy(self.take(length)?).into_owned();
        self.at += 1;
        Ok(text)
    }

    /// 다른 오브젝트를 가리키는 값(파일 번호, PathId). 파일 번호가 0이면 같은 파일이다.
    pub fn pointer(&mut self) -> Result<(i32, i64), String> {
        Ok((self.i32()?, self.i64()?))
    }
}

/// 시험용 MonoBehaviour 바이트를 만든다.
#[cfg(test)]
#[derive(Default)]
pub struct Bytes(pub Vec<u8>);

#[cfg(test)]
#[allow(dead_code)]
impl Bytes {
    pub fn int(mut self, value: i32) -> Self {
        self.0.extend(value.to_le_bytes());
        self
    }

    pub fn text(mut self, text: &str) -> Self {
        self = self.int(text.len() as i32);
        self.0.extend(text.as_bytes());
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        self
    }

    pub fn pointer(mut self, file: i32, id: i64) -> Self {
        self = self.int(file);
        self.0.extend(id.to_le_bytes());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_aligned_values_and_rejects_broken_lengths() {
        let data = Bytes::default().text("가나").int(7).pointer(1, -5).0;
        let mut r = Reader::new(&data);
        assert_eq!(r.text().unwrap(), "가나");
        assert_eq!(r.i32().unwrap(), 7);
        assert_eq!(r.pointer().unwrap(), (1, -5));
        assert_eq!(r.position(), data.len());
        assert!(r.u8().is_err());

        assert!(Reader::new(&Bytes::default().int(999).0).text().is_err());
        assert!(Reader::new(&Bytes::default().int(-1).0).count(4).is_err());
        assert!(Reader::new(b"no end").cstring().is_err());
        assert_eq!(Reader::big_endian(&[0, 0, 1, 0]).u32().unwrap(), 256);
    }
}
