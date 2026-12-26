import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  CheckCircle2,
  Copy,
  Download,
  FileCode2,
  FolderOpen,
  Music,
  RefreshCw,
  Save,
  Search,
} from "lucide-react";
import { SongRow } from "./SongRow";
import type {
  ExtractBatchResult,
  ExtractOptions,
  IndexResponse,
  SongDetailResponse,
} from "./types";

const AUDIO_FORMATS = ["ogg", "mp3", "wav", "flac"] as const;
const RESERVED_DEVICE_RE = /^(?:CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(?:COM|LPT)[1-9\u00b9\u00b2\u00b3])$/i;

function sanitizeSaveName(raw: string): string {
  let s = raw.replace(/[<>:"/\\|?*\x00-\x1f\x7f]/g, "_");
  s = Array.from(s).slice(0, 120).join("").trim().replace(/[. ]+$/, "");
  if (!s) return "chart";
  const dot = s.indexOf(".");
  const stem = (dot === -1 ? s : s.slice(0, dot)).trimEnd();
  if (RESERVED_DEVICE_RE.test(stem)) {
    s = dot === -1 ? `${s}_` : `${s.slice(0, dot)}_${s.slice(dot)}`;
  }
  return s;
}

export default function App() {
  const [gamePath, setGamePath] = useState("");
  const [ffmpegPath, setFfmpegPath] = useState<string | null>(null);
  const [indexData, setIndexData] = useState<IndexResponse | null>(null);
  const [loadingIndex, setLoadingIndex] = useState(false);

  const [groupFilter, setGroupFilter] = useState<string>("all");
  const [audioOnly, setAudioOnly] = useState(false);
  const [query, setQuery] = useState("");
  const [checkedIds, setCheckedIds] = useState<Set<string>>(() => new Set());

  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<SongDetailResponse | null>(null);
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [activeTab, setActiveTab] = useState<"bms" | "osu" | "extract">("bms");
  const [selectedChartIdx, setSelectedChartIdx] = useState(0);

  // 일괄 추출 설정
  const [outputDir, setOutputDir] = useState("H:\\UNBEATABLE_Export_RS");
  const [formats, setFormats] = useState<string[]>(["ogg"]);
  const [includeBms, setIncludeBms] = useState(true);
  const [includeRawOsu, setIncludeRawOsu] = useState(false);
  const [includeCover, setIncludeCover] = useState(true);
  const [embedTags, setEmbedTags] = useState(true);
  const [flatLayout, setFlatLayout] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [savingFile, setSavingFile] = useState(false);
  const [lastExport, setLastExport] = useState<ExtractBatchResult | null>(null);

  const [statusNote, setStatusNote] = useState("준비됨");
  const [libraryVersion, setLibraryVersion] = useState(0);
  const scanSeqRef = useRef(0);

  const runIndex = useCallback(
    async (overridePath?: string) => {
      const seq = ++scanSeqRef.current;
      setLoadingIndex(true);
      setStatusNote("UNBEATABLE 에셋(resources.assets + DLC + FSB5 뱅크) 병렬 스캔 중...");
      try {
        const res = await invoke<IndexResponse>("load_library", {
          path: (overridePath ?? gamePath) || null,
        });
        if (seq !== scanSeqRef.current) return;
        setIndexData(res);
        setCheckedIds(new Set());
        setLibraryVersion((v) => v + 1);
        const warnSuffix =
          res.scanWarnings.length > 0 ? ` · 스캔 경고 ${res.scanWarnings.length}건` : "";
        setStatusNote(
          `스캔 완료: ${res.totalSongs}곡 / ${res.totalCharts}개 차트 (본편 ${res.baseSongs}, DLC ${res.dlcSongs}, FSB5 샘플 ${res.audioSampleCount}개) — ${res.durationMs} ms${warnSuffix}`
        );
        if (res.songs.length > 0) {
          setSelectedId(res.songs[0].id);
        } else {
          setSelectedId(null);
          setDetail(null);
        }
      } catch (e) {
        if (seq !== scanSeqRef.current) return;
        setStatusNote(`스캔 실패: ${String(e)}`);
      } finally {
        if (seq === scanSeqRef.current) {
          setLoadingIndex(false);
        }
      }
    },
    [gamePath]
  );

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const [defPath, ff] = await invoke<[string, string | null]>("get_default_paths");
        if (cancelled) return;
        setGamePath(defPath);
        setFfmpegPath(ff);
        await runIndex(defPath);
      } catch (e) {
        if (!cancelled) {
          setStatusNote(`초기화 실패: ${String(e)}`);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!selectedId) {
      setDetail(null);
      return;
    }
    let cancelled = false;
    setDetail(null);
    setSelectedChartIdx(0);
    setLoadingDetail(true);
    void (async () => {
      try {
        const res = await invoke<SongDetailResponse>("load_song_detail", {
          id: selectedId,
        });
        if (!cancelled) {
          setDetail(res);
          setSelectedChartIdx(0);
        }
      } catch (e) {
        if (!cancelled) {
          setDetail(null);
          setSelectedChartIdx(0);
          setStatusNote(`곡 로드 실패: ${String(e)}`);
        }
      } finally {
        if (!cancelled) setLoadingDetail(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [selectedId, libraryVersion]);

  const filteredSongs = useMemo(() => {
    if (!indexData) return [];
    const tokens = query
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);
    return indexData.songs.filter((s) => {
      if (groupFilter !== "all" && s.sourceGroup !== groupFilter) return false;
      if (audioOnly && !s.hasAudio) return false;
      if (tokens.length === 0) return true;
      const blob = [
        s.title,
        s.artist,
        s.audioKey,
        s.sourceGroup,
        s.matchedAudioName ?? "",
        s.difficulties.join(" "),
      ]
        .join(" ")
        .toLowerCase();
      return tokens.every((t) => blob.includes(t));
    });
  }, [indexData, groupFilter, audioOnly, query]);

  const activeDetail = detail && detail.id === selectedId ? detail : null;
  const currentChart = activeDetail?.charts[selectedChartIdx] ?? null;

  const browseGameFolder = async () => {
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "UNBEATABLE 게임 폴더 선택",
      });
      if (typeof picked === "string" && picked.trim()) {
        setGamePath(picked);
        await runIndex(picked);
      }
    } catch (e) {
      setStatusNote(`게임 폴더 선택 실패: ${String(e)}`);
    }
  };

  const browseOutputFolder = async () => {
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "추출 대상 폴더 선택",
      });
      if (typeof picked === "string" && picked.trim()) {
        setOutputDir(picked);
      }
    } catch (e) {
      setStatusNote(`출력 폴더 선택 실패: ${String(e)}`);
    }
  };

  const toggleCheck = (id: string) => {
    setCheckedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const selectAllFiltered = () => {
    setCheckedIds(new Set(filteredSongs.map((s) => s.id)));
  };

  const clearChecked = () => {
    setCheckedIds(new Set());
  };

  const toggleFormat = (fmt: string) => {
    setFormats((prev) =>
      prev.includes(fmt) ? prev.filter((x) => x !== fmt) : [...prev, fmt]
    );
  };

  const copyBms = async () => {
    if (!activeDetail || !currentChart || loadingDetail) return;
    const text = activeTab === "osu" ? currentChart.rawOsuText : currentChart.bmsText;
    try {
      await navigator.clipboard.writeText(text);
      setStatusNote(
        activeTab === "osu"
          ? "원본 .osu 텍스트를 클립보드에 복사했습니다."
          : "BMS 텍스트를 클립보드에 복사했습니다."
      );
    } catch (e) {
      setStatusNote(`클립보드 복사 실패: ${String(e)}`);
    }
  };

  const saveCurrentChart = async () => {
    if (!activeDetail || !currentChart || savingFile || loadingDetail) return;
    const isOsu = activeTab === "osu";
    const ext = isOsu ? "osu" : "bms";
    setSavingFile(true);
    try {
      const picked = await save({
        title: isOsu ? "원본 .osu 저장" : "BMS 파일 저장",
        defaultPath: `${sanitizeSaveName(`${activeDetail.id}_${currentChart.difficulty}`)}.${ext}`,
        filters: [{ name: isOsu ? "osu Beatmap" : "BMS Chart", extensions: [ext] }],
      });
      if (!picked) return;
      const content = isOsu ? currentChart.rawOsuText : currentChart.bmsText;
      const bytes = await invoke<number>("save_text_file", { path: picked, content });
      setStatusNote(`저장 완료: ${picked} (${bytes.toLocaleString()} bytes)`);
    } catch (e) {
      setStatusNote(`파일 저장 실패: ${String(e)}`);
    } finally {
      setSavingFile(false);
    }
  };

  const runExport = async (ids: string[]) => {
    if (exporting || loadingIndex) return;
    if (ids.length === 0) {
      setStatusNote("추출할 곡을 먼저 선택해 주세요.");
      return;
    }
    if (!outputDir.trim()) {
      setStatusNote("출력 폴더를 먼저 지정해 주세요.");
      return;
    }
    if (formats.length === 0 && !includeBms && !includeRawOsu && !includeCover) {
      setStatusNote("추출할 항목(음원 포맷, .bms, .osu, 커버)을 하나 이상 선택해 주세요.");
      return;
    }
    setExporting(true);
    setActiveTab("extract");
    setStatusNote(`${ids.length}곡 병렬 추출 중...`);
    try {
      const options: ExtractOptions = {
        formats,
        includeBms,
        includeRawOsu,
        includeCover,
        embedTags,
        flatLayout,
      };
      const res = await invoke<ExtractBatchResult>("export_songs", {
        ids,
        outputDir,
        options,
      });
      setLastExport(res);
      setStatusNote(
        `추출 완료: 성공 ${res.succeeded} / 실패 ${res.failed} (${res.durationMs} ms) → ${res.outputRoot}`
      );
    } catch (e) {
      setStatusNote(`추출 실패: ${String(e)}`);
    } finally {
      setExporting(false);
    }
  };

  const openExportFolder = async (path: string) => {
    try {
      await invoke("open_folder", { path });
    } catch (e) {
      setStatusNote(`폴더 열기 실패: ${String(e)}`);
    }
  };

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <Music size={18} color="#fb7185" />
          <span className="brand-title">UNBEATABLE BMS Viewer RS</span>
          <span className="brand-pill">Tauri v2 · Rust</span>
        </div>

        <div className="path-bar">
          <input
            className="text-input"
            value={gamePath}
            onChange={(e) => setGamePath(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !loadingIndex) void runIndex();
            }}
            placeholder="H:\steam\steamapps\common\UNBEATABLE"
          />
          <button className="btn" onClick={browseGameFolder} disabled={loadingIndex}>
            <FolderOpen size={14} /> 폴더
          </button>
          <button
            className="btn btn-primary"
            onClick={() => void runIndex()}
            disabled={loadingIndex}
          >
            <RefreshCw size={14} /> {loadingIndex ? "스캔 중..." : "스캔"}
          </button>
        </div>
      </header>

      <div className="workspace">
        <aside className="left-pane">
          <div className="left-controls">
            <div className="search-row">
              <div className="search-box">
                <Search size={14} className="search-icon" />
                <input
                  className="text-input"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="곡명 · 아티스트 · 오디오 키 · 난이도 검색..."
                />
              </div>
            </div>

            <div className="filter-row">
              <div className="pill-group">
                <button
                  className={`chip ${groupFilter === "all" ? "active" : ""}`}
                  onClick={() => setGroupFilter("all")}
                >
                  전체 ({indexData?.totalSongs ?? 0})
                </button>
                {(indexData?.sourceGroups ?? []).map((grp) => (
                  <button
                    key={grp}
                    className={`chip ${groupFilter === grp ? "active" : ""}`}
                    onClick={() => setGroupFilter(grp)}
                  >
                    {grp}
                  </button>
                ))}
              </div>
              <label className="checkbox-label" style={{ fontSize: 11, color: "var(--muted)" }}>
                <input
                  type="checkbox"
                  checked={audioOnly}
                  onChange={(e) => setAudioOnly(e.target.checked)}
                />
                음원 매칭만
              </label>
            </div>
          </div>

          <div className="batch-bar">
            <span>
              표시 {filteredSongs.length}곡 · 선택 {checkedIds.size}곡
            </span>
            <div className="batch-actions">
              <button className="link-btn" onClick={selectAllFiltered}>
                전체 선택
              </button>
              <button className="link-btn" onClick={clearChecked}>
                해제
              </button>
              <button
                className="btn btn-sky"
                style={{ padding: "3px 8px", fontSize: 11 }}
                disabled={checkedIds.size === 0 || exporting || loadingIndex}
                onClick={() => void runExport(Array.from(checkedIds))}
              >
                <Download size={12} /> 선택 추출 ({checkedIds.size})
              </button>
            </div>
          </div>

          <div className="song-list" role="listbox" aria-label="곡 목록">
            {filteredSongs.map((s) => (
              <SongRow
                key={s.id}
                id={s.id}
                row={s.row}
                selected={selectedId === s.id}
                checked={checkedIds.has(s.id)}
                onSelect={() => setSelectedId(s.id)}
                onCheck={() => toggleCheck(s.id)}
                badge={
                  s.sourceGroup !== "본편" && <span className="badge badge-dlc">DLC</span>
                }
              />
            ))}
            {filteredSongs.length === 0 && (
              <div className="empty-state">표시할 곡이 없습니다.</div>
            )}
          </div>
        </aside>

        <main className="right-pane">
          {indexData && indexData.scanWarnings.length > 0 && (
            <div
              className="notice-box"
              style={{ flexShrink: 0, maxHeight: 96, overflowY: "auto" }}
            >
              {indexData.scanWarnings.join("\n")}
            </div>
          )}
          {activeDetail ? (
            <>
              <div className="detail-header">
                <div className="cover-box">
                  {activeDetail.coverDataUrl ? (
                    <img src={activeDetail.coverDataUrl} alt={activeDetail.title} />
                  ) : (
                    <span>커버 없음</span>
                  )}
                </div>
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div className="detail-title">
                    {activeDetail.artist
                      ? `${activeDetail.title} - ${activeDetail.artist}`
                      : activeDetail.title}
                  </div>
                  <div className="detail-sub">
                    AudioKey: <code>{activeDetail.audioKey || "-"}</code>
                    {activeDetail.matchedAudioName
                      ? ` · FSB5: ${activeDetail.matchedAudioName}`
                      : " · FSB5 미매칭"}
                  </div>
                </div>
                <div style={{ display: "flex", gap: 6 }}>
                  <button
                    className="btn btn-sky"
                    disabled={exporting || loadingDetail || loadingIndex}
                    onClick={() => void runExport([activeDetail.id])}
                  >
                    <Download size={14} /> 현재 곡 추출
                  </button>
                </div>
              </div>

              <div className="tab-bar">
                <div className="tabs">
                  <button
                    className={`tab-btn ${activeTab === "bms" ? "active" : ""}`}
                    onClick={() => setActiveTab("bms")}
                  >
                    BMS 뷰어
                  </button>
                  <button
                    className={`tab-btn ${activeTab === "osu" ? "active" : ""}`}
                    onClick={() => setActiveTab("osu")}
                  >
                    원본 .osu
                  </button>
                  <button
                    className={`tab-btn ${activeTab === "extract" ? "active" : ""}`}
                    onClick={() => setActiveTab("extract")}
                  >
                    일괄 추출 · 결과
                  </button>
                </div>

                {activeTab !== "extract" && !loadingDetail && currentChart && (
                  <div style={{ display: "flex", gap: 6 }}>
                    <button className="btn" onClick={copyBms} disabled={loadingDetail}>
                      <Copy size={13} /> 복사
                    </button>
                    <button
                      className="btn btn-primary"
                      onClick={saveCurrentChart}
                      disabled={exporting || savingFile || loadingDetail}
                    >
                      <Save size={13} /> {activeTab === "osu" ? ".osu 저장" : ".bms 저장"}
                    </button>
                  </div>
                )}
              </div>

              {activeTab !== "extract" ? (
                <>
                  <div className="diff-bar">
                    <div className="diff-pills">
                      {activeDetail.charts.map((c, i) => (
                        <button
                          key={`${c.name}-${i}`}
                          className={`diff-pill ${i === selectedChartIdx ? "active" : ""}`}
                          onClick={() => setSelectedChartIdx(i)}
                        >
                          [{c.difficulty}] {c.name}
                          {c.bmsWarnings.length > 0 ? " · 경고" : ""}
                        </button>
                      ))}
                    </div>
                  </div>

                  {currentChart && (
                    <>
                      <div className="stats-row">
                        <span className="stat-item">
                          BPM <strong>{currentChart.initialBpm.toFixed(2)}</strong>
                          {currentChart.bpmChangeCount > 0 &&
                            ` (변속 ${currentChart.bpmChangeCount}회)`}
                        </span>
                        <span className="stat-item">
                          노트 <strong>{currentChart.noteCount}</strong> (탭{" "}
                          {currentChart.tapCount} / 롱 {currentChart.holdCount} / 플립{" "}
                          {currentChart.flipCount})
                        </span>
                        <span className="stat-item">
                          길이 <strong>{currentChart.durationSec.toFixed(1)}초</strong>
                        </span>
                        <span className="stat-item">
                          소스 <strong>{currentChart.sourceGroup}</strong>
                        </span>
                      </div>
                      {activeTab === "bms" && currentChart.bmsWarnings.length > 0 && (
                        <div className="notice-box">{currentChart.bmsWarnings.join("\n")}</div>
                      )}
                      <pre className="code-viewer">
                        {loadingDetail
                          ? "불러오는 중..."
                          : activeTab === "osu"
                            ? currentChart.rawOsuText
                            : currentChart.bmsText}
                      </pre>
                    </>
                  )}
                </>
              ) : (
                <div className="extract-pane">
                  <div className="card">
                    <div className="card-title">추출 옵션</div>
                    <div style={{ display: "flex", gap: 8 }}>
                      <input
                        className="text-input"
                        value={outputDir}
                        onChange={(e) => setOutputDir(e.target.value)}
                      />
                      <button className="btn" onClick={browseOutputFolder}>
                        <FolderOpen size={14} /> 출력 폴더
                      </button>
                      <button
                        className="btn"
                        onClick={() => void openExportFolder(outputDir)}
                      >
                        열기
                      </button>
                    </div>

                    <div className="option-grid">
                      <span style={{ color: "var(--muted)", fontSize: 12 }}>음원 포맷:</span>
                      {AUDIO_FORMATS.map((fmt) => (
                        <label key={fmt} className="checkbox-label">
                          <input
                            type="checkbox"
                            checked={formats.includes(fmt)}
                            onChange={() => toggleFormat(fmt)}
                          />
                          {fmt.toUpperCase()}
                        </label>
                      ))}
                    </div>

                    <div className="option-grid">
                      <label className="checkbox-label">
                        <input
                          type="checkbox"
                          checked={includeBms}
                          onChange={(e) => setIncludeBms(e.target.checked)}
                        />
                        전 난이도 .bms 포함
                      </label>
                      <label className="checkbox-label">
                        <input
                          type="checkbox"
                          checked={includeRawOsu}
                          onChange={(e) => setIncludeRawOsu(e.target.checked)}
                        />
                        원본 .osu 포함
                      </label>
                      <label className="checkbox-label">
                        <input
                          type="checkbox"
                          checked={includeCover}
                          onChange={(e) => setIncludeCover(e.target.checked)}
                        />
                        커버 이미지 포함
                      </label>
                      <label className="checkbox-label">
                        <input
                          type="checkbox"
                          checked={embedTags}
                          onChange={(e) => setEmbedTags(e.target.checked)}
                        />
                        음원 메타데이터 태그 삽입
                      </label>
                      <label className="checkbox-label">
                        <input
                          type="checkbox"
                          checked={flatLayout}
                          onChange={(e) => setFlatLayout(e.target.checked)}
                        />
                        단일 폴더(Flat) 저장
                      </label>
                    </div>

                    <div style={{ display: "flex", gap: 8 }}>
                      <button
                        className="btn btn-primary"
                        disabled={exporting || loadingIndex || checkedIds.size === 0}
                        onClick={() => void runExport(Array.from(checkedIds))}
                      >
                        <Download size={14} /> 선택 {checkedIds.size}곡 일괄 추출
                      </button>
                      <button
                        className="btn btn-sky"
                        disabled={exporting || loadingDetail || loadingIndex}
                        onClick={() => void runExport([activeDetail.id])}
                      >
                        <FileCode2 size={14} /> 현재 곡만 추출
                      </button>
                    </div>
                  </div>

                  {lastExport && (
                    <div className="card">
                      <div
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                        }}
                      >
                        <div className="card-title">
                          <CheckCircle2
                            size={14}
                            style={{ verticalAlign: "middle", marginRight: 6 }}
                            color="#34d399"
                          />
                          최근 추출 결과 — 성공 {lastExport.succeeded} / 실패{" "}
                          {lastExport.failed} ({lastExport.durationMs} ms)
                        </div>
                        <button
                          className="btn"
                          onClick={() => void openExportFolder(lastExport.outputRoot)}
                        >
                          <FolderOpen size={13} /> 결과 폴더 열기
                        </button>
                      </div>

                      <div className="result-list">
                        {lastExport.results.map((r) => (
                          <div key={r.id} className="result-item">
                            <div>
                              <div style={{ fontWeight: 600 }}>{r.title}</div>
                              <div style={{ fontSize: 11, color: "var(--muted)" }}>
                                파일 {r.exportedFiles.length}개 (BMS {r.bmsCount}개) ·{" "}
                                {r.outputDir}
                              </div>
                              {r.warnings.map((w, idx) => (
                                <div key={idx} className="result-warn">
                                  ⚠ {w}
                                </div>
                              ))}
                              {r.error && <div className="result-err">✖ {r.error}</div>}
                            </div>
                            <button
                              className="btn"
                              onClick={() => void openExportFolder(r.outputDir)}
                            >
                              열기
                            </button>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              )}
            </>
          ) : (
            <div className="empty-state">왼쪽 목록에서 곡을 선택하세요.</div>
          )}
        </main>
      </div>

      <footer className="statusbar">
        <span>{statusNote}</span>
        <span>
          FFmpeg: {ffmpegPath ? ffmpegPath : "미발견 (음원 변환 비활성)"}
        </span>
      </footer>
    </div>
  );
}
