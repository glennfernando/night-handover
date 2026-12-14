import type {
  AnswersSnapshot,
  ApplyLateResponse,
  DataAuditReport,
  HandoverReceipt,
  HeatmapResponse,
  Incident,
  MaintenanceWindow,
  OverviewResponse,
  ReplayResponse,
  RuleSet,
  SleepingSuspect,
  UploadedFilesStatus,
} from './types';

async function fetchJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, init);
  if (!res.ok) {
    const text = await res.text();
    let message = text || `HTTP ${res.status}`;
    try {
      const parsed = JSON.parse(text) as { error?: string };
      if (parsed?.error) {
        message = parsed.error;
      }
    } catch {
      // keep raw text
    }
    throw new Error(message);
  }
  return res.json() as Promise<T>;
}

export type UploadCsvKind = 'kpi_5min' | 'cells' | 'maintenance' | 'kpi_late';

export const api = {
  getFiles: () => fetchJson<UploadedFilesStatus>('/api/files'),
  uploadCsvFile: (kind: UploadCsvKind, file: File) =>
    fetchJson<UploadedFilesStatus>(`/api/upload/${kind}`, {
      method: 'POST',
      headers: { 'Content-Type': 'text/csv' },
      body: file,
    }),
  runPipeline: (payload?: { workers?: number; rules?: RuleSet }) =>
    fetchJson<OverviewResponse>('/api/run', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload ?? {}),
    }),
  applyLate: (minDownIntervals: number) =>
    fetchJson<ApplyLateResponse>('/api/apply-late', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ min_down_intervals: minDownIntervals }),
    }),
  getReceipt: () => fetchJson<HandoverReceipt>('/api/receipt'),
  getOverview: () => fetchJson<OverviewResponse>('/api/overview'),
  getAnswers: () => fetchJson<AnswersSnapshot>('/api/answers'),
  getIncidents: (params?: { planned?: string; site?: string; vendor?: string }) => {
    const qs = new URLSearchParams();
    if (params?.planned === 'true' || params?.planned === 'false') {
      qs.set('planned', params.planned);
    }
    if (params?.site) qs.set('site', params.site);
    if (params?.vendor && params.vendor !== 'ALL') qs.set('vendor', params.vendor);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return fetchJson<Incident[]>(`/api/incidents${suffix}`);
  },
  getHeatmap: (metric: 'status' | 'volume' | 'prb', from?: number, to?: number) => {
    const qs = new URLSearchParams({ metric });
    if (from !== undefined) qs.set('from', String(from));
    if (to !== undefined) qs.set('to', String(to));
    return fetchJson<HeatmapResponse>(`/api/heatmap?${qs.toString()}`);
  },
  getSleeping: () => fetchJson<SleepingSuspect[]>('/api/sleeping'),
  getAudit: () => fetchJson<DataAuditReport>('/api/audit'),
  getRules: () => fetchJson<RuleSet>('/api/rules'),
  getMaintenance: () => fetchJson<MaintenanceWindow[]>('/api/maintenance'),
  postReplay: (payload: { rules?: RuleSet; data_dir?: string; is_replay?: boolean }) =>
    fetchJson<ReplayResponse>('/api/replay', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    }),
};

export function formatTimestamp(epochSecs: number, useIst: boolean): string {
  const offsetMs = useIst ? 5.5 * 3600 * 1000 : 0;
  const d = new Date(epochSecs * 1000 + offsetMs);
  const pad = (n: number) => String(n).padStart(2, '0');
  const yyyy = d.getUTCFullYear();
  const mm = pad(d.getUTCMonth() + 1);
  const dd = pad(d.getUTCDate());
  const hh = pad(d.getUTCHours());
  const min = pad(d.getUTCMinutes());
  return `${yyyy}-${mm}-${dd} ${hh}:${min} ${useIst ? 'IST' : 'UTC'}`;
}

export function formatElapsed(ms: number): string {
  const totalSecs = ms / 1000;
  const mins = Math.floor(totalSecs / 60);
  const secs = (totalSecs % 60).toFixed(1).padStart(4, '0');
  return `${String(mins).padStart(2, '0')}:${secs}`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}
