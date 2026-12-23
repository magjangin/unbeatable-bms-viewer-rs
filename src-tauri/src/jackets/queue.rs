//! 읽을 자켓의 차례를 정한다. 방금 화면에 들어온 줄이 먼저고, 한 파일은 한 작업자만 연다
//! (게임에 따라 자켓이 모두 한 번들에 들어 있어서, 여럿이 열면 같은 파일을 여러 번 풀게 된다).

use std::collections::HashSet;
use std::path::PathBuf;

use super::JacketRef;

pub struct JacketQueue<T> {
    pending: Vec<(JacketRef, T)>,
    held: HashSet<PathBuf>,
}

impl<T> Default for JacketQueue<T> {
    fn default() -> Self {
        Self {
            pending: Vec::new(),
            held: HashSet::new(),
        }
    }
}

impl<T> JacketQueue<T> {
    pub fn push(&mut self, key: JacketRef, job: T) {
        self.pending.push((key, job));
    }

    /// 다음에 읽을 것을 꺼낸다. `mine`은 이 작업자가 지금 열어 둔 파일이고, 꺼낸 파일로 바뀐다.
    /// 할 일이 없으면 열어 둔 파일을 내려놓고 `None`을 돌려준다.
    pub fn take(&mut self, mine: &mut Option<PathBuf>) -> Option<(JacketRef, T)> {
        let index = self.pending.iter().rposition(|(key, _)| {
            mine.as_ref() == Some(&key.file) || !self.held.contains(&key.file)
        });
        let taken = index.map(|i| self.pending.remove(i));
        let next = taken.as_ref().map(|(key, _)| key.file.clone());
        if *mine != next {
            if let Some(old) = mine.take() {
                self.held.remove(&old);
            }
            self.held.extend(next.clone());
            *mine = next;
        }
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_and_one_worker_per_file() {
        let mut queue = JacketQueue::default();
        for (n, (file, asset)) in [("a", "1"), ("b", "1"), ("b", "2")].into_iter().enumerate() {
            queue.push(JacketRef::new(file, asset), n);
        }
        let (mut first, mut second) = (None, None);
        let mut take = |worker: &mut Option<PathBuf>| queue.take(worker).map(|(_, n)| n);

        assert_eq!(take(&mut first), Some(2));
        assert_eq!(take(&mut second), Some(0)); // b는 첫 작업자가 잡고 있다.
        assert_eq!(take(&mut second), None);
        assert_eq!(second, None);
        assert_eq!(take(&mut first), Some(1));
        assert_eq!(take(&mut first), None);
        assert!(queue.held.is_empty());
    }
}
