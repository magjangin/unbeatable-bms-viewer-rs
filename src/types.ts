import type { ListRow } from "./SongRow";

export interface SongEntry {
  id: string;
  title: string;
  artist: string;
  audioKey: string;
  sourceGroup: string;
  chartCount: number;
  difficulties: string[];
  hasAudio: boolean;
  matchedAudioName: string | null;
  row: ListRow;
}

export interface IndexResponse {
  gameRoot: string;
  totalSongs: number;
  totalCharts: number;
  baseSongs: number;
  dlcSongs: number;
  audioSampleCount: number;
  sourceGroups: string[];
  scanWarnings: string[];
  durationMs: number;
  songs: SongEntry[];
}

export interface ChartViewItem {
  name: string;
  difficulty: string;
  sourceFile: string;
  sourceGroup: string;
  isBundle: boolean;
  initialBpm: number;
  durationSec: number;
  noteCount: number;
  tapCount: number;
  holdCount: number;
  flipCount: number;
  bpmChangeCount: number;
  bmsText: string;
  rawOsuText: string;
  /** BMS 변환 중 생긴 경고 (겹친 이벤트 병합, BPM 테이블 초과, 동기 불일치) */
  bmsWarnings: string[];
}

export interface SongDetailResponse {
  id: string;
  title: string;
  artist: string;
  audioKey: string;
  hasAudio: boolean;
  matchedAudioName: string | null;
  coverDataUrl: string | null;
  charts: ChartViewItem[];
  loadMs: number;
}

export interface ExtractOptions {
  formats: string[];
  includeBms: boolean;
  includeRawOsu: boolean;
  includeCover: boolean;
  embedTags: boolean;
  flatLayout: boolean;
}

export interface SongExportResult {
  id: string;
  title: string;
  outputDir: string;
  exportedFiles: string[];
  bmsCount: number;
  warnings: string[];
  error: string | null;
}

export interface ExtractBatchResult {
  outputRoot: string;
  totalSongs: number;
  succeeded: number;
  failed: number;
  durationMs: number;
  results: SongExportResult[];
}
