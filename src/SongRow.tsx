import { useState } from "react";
import type { ReactNode } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import "./song-row.css";

/** 곡 목록의 한 줄에 보일 것. Rust의 `jackets::ListRow`와 같다. */
export interface ListRow {
  title: string;
  artist: string | null;
  info: string | null;
  hasJacket: boolean;
}

/** 상세 화면에 보일 "제목 - 아티스트" */
export const fullTitle = (row: ListRow) => (row.artist ? `${row.title} - ${row.artist}` : row.title);

/** 제목 가나다순 */
export const byTitle = (a: { row: ListRow }, b: { row: ListRow }) =>
  a.row.title.localeCompare(b.row.title, "ko");

/** 자켓 한 칸. 화면에 보일 때 읽고, 그림이 없으면 음표를 보여 준다. */
function Jacket({ id }: { id: string | null }) {
  const [state, setState] = useState<"loading" | "ready" | "none">("loading");
  return (
    <span className={`jacket ${state}`} aria-hidden="true">
      ♪
      {id !== null && state !== "none" && (
        <img
          src={convertFileSrc(id, "jacket")}
          alt=""
          loading="lazy"
          decoding="async"
          draggable={false}
          onLoad={() => setState("ready")}
          onError={() => setState("none")}
        />
      )}
    </span>
  );
}

interface SongRowProps {
  id: string;
  row: ListRow;
  selected: boolean;
  checked: boolean;
  onSelect: () => void;
  onCheck: () => void;
  /** 정보 줄 앞에 붙일 표시(앨범, DLC 등) */
  badge?: ReactNode;
}

/** 리듬게임 곡 목록처럼 맨 왼쪽에 자켓이 오는 줄. BMS 뷰어 `-rs`판 8곳이 같은 파일을 쓴다. */
export function SongRow({ id, row, selected, checked, onSelect, onCheck, badge }: SongRowProps) {
  const tip = [row.title, row.artist, row.info].filter(Boolean).join("\n");
  return (
    <div
      className={`song-row ${selected ? "selected" : ""}`}
      role="option"
      aria-selected={selected}
      tabIndex={0}
      title={tip}
      onClick={onSelect}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget) return;
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onSelect();
        }
      }}
    >
      <Jacket key={row.hasJacket ? id : "none"} id={row.hasJacket ? id : null} />
      <div className="song-text">
        <div className="song-title">{row.title}</div>
        {row.artist && <div className="song-artist">{row.artist}</div>}
        {(row.info || badge) && (
          <div className="song-info">
            {badge}
            <span>{row.info}</span>
          </div>
        )}
      </div>
      <input
        type="checkbox"
        checked={checked}
        aria-label={`${row.title} 추출 선택`}
        title="여러 곡을 한꺼번에 추출할 때 체크합니다."
        onClick={(e) => e.stopPropagation()}
        onChange={onCheck}
      />
    </div>
  );
}
