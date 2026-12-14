import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Alert,
  Box,
  CircularProgress,
  Container,
  Tab,
  Tabs,
} from '@mui/material';
import DashboardIcon from '@mui/icons-material/Dashboard';
import WarningIcon from '@mui/icons-material/Warning';
import GridOnIcon from '@mui/icons-material/GridOn';
import NightsStayIcon from '@mui/icons-material/NightsStay';
import TuneIcon from '@mui/icons-material/Tune';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { api, type UploadCsvKind } from './api';
import { PipelineStatusBar } from './components/PipelineStatusBar';
import { OverviewAnswersTab } from './components/OverviewAnswersTab';
import { IncidentsTab } from './components/IncidentsTab';
import { CellMapTab } from './components/CellMapTab';
import { SleepingCellsTab } from './components/SleepingCellsTab';
import { ReplayAuditTab } from './components/ReplayAuditTab';
import { RuntimeUploadPanel } from './components/RuntimeUploadPanel';
import { ErrorBoundary } from './components/ErrorBoundary';
import type {
  AnswerEntry,
  AnswerKey,
  AnswersSnapshot,
  ConsoleLogEntry,
  LateApplyStats,
  PipelineProgress,
  ReplayDiff,
  RuleSet,
  ScenarioMatrixEntry,
} from './types';

const INITIAL_ANSWERS: AnswerEntry[] = [
  { key: 'A1', label: 'Clean readings (after R1)', value: '', firstEnteredIso: null, firstEnteredElapsedMs: null, autoFilled: false },
  { key: 'A2', label: 'Total traffic in GB (R3, 2 decimals)', value: '', firstEnteredIso: null, firstEnteredElapsedMs: null, autoFilled: false },
  { key: 'A3', label: 'Unplanned incidents (R4 + R5 + R6)', value: '', firstEnteredIso: null, firstEnteredElapsedMs: null, autoFilled: false },
  { key: 'A4', label: 'Mean PRB in % (R7, 2 decimals)', value: '', firstEnteredIso: null, firstEnteredElapsedMs: null, autoFilled: false },
  { key: 'A5', label: 'Sleeping cells (>90% confidence)', value: '', firstEnteredIso: null, firstEnteredElapsedMs: null, autoFilled: false },
  { key: 'A6', label: 'Traffic in GB after change request', value: '', firstEnteredIso: null, firstEnteredElapsedMs: null, autoFilled: false },
  { key: 'A7', label: 'Unplanned incidents after change request', value: '', firstEnteredIso: null, firstEnteredElapsedMs: null, autoFilled: false },
];

export const App: React.FC = () => {
  const queryClient = useQueryClient();
  const pageLoadTimeRef = useRef<number>(Date.now());
  const seenProgressKeyRef = useRef<Set<string>>(new Set());

  const [tabIndex, setTabIndex] = useState(0);
  const [workerCount, setWorkerCount] = useState(4);
  const [useIst, setUseIst] = useState(false);
  const [heatmapMetric, setHeatmapMetric] = useState<'status' | 'volume' | 'prb'>('status');
  const [mapFocus, setMapFocus] = useState<{ siteFilter: string; range: [number, number] } | null>(null);

  const [progress, setProgress] = useState<PipelineProgress | null>(null);
  const [hasCompletedRun, setHasCompletedRun] = useState(false);
  const [sseConnected, setSseConnected] = useState(false);
  const [answers, setAnswers] = useState<AnswerEntry[]>(INITIAL_ANSWERS);
  const [logs, setLogs] = useState<ConsoleLogEntry[]>([]);
  const [lastDiff, setLastDiff] = useState<ReplayDiff | null>(null);
  const [lateStats, setLateStats] = useState<LateApplyStats | null>(null);
  const [scenarios, setScenarios] = useState<ScenarioMatrixEntry[]>([]);

  const appendLog = useCallback(
    (source: ConsoleLogEntry['source'], message: string) => {
      const now = Date.now();
      const isoTime = new Date(now).toISOString();
      const elapsedMs = now - pageLoadTimeRef.current;
      console.log(`[NightHandover][${source}][${isoTime} +${elapsedMs}ms] ${message}`);
      setLogs((prev) => [
        ...prev.slice(-249),
        {
          id: `${now}-${Math.random().toString(36).slice(2, 7)}`,
          isoTime,
          elapsedMs,
          source,
          message,
        },
      ]);
    },
    []
  );

  // Sync computed answers into the Answers Panel, preserving first-entry timestamps forever (T11.3)
  const syncComputedAnswers = useCallback(
    (snap: AnswersSnapshot) => {
      const now = Date.now();
      const iso = new Date(now).toISOString();
      const elapsed = now - pageLoadTimeRef.current;

      const computed: Partial<Record<AnswerKey, string>> = {
        A1: String(snap.a1_clean_readings),
        A2: snap.a2_total_traffic_gb.toFixed(2),
        A3: String(snap.a3_unplanned_incidents),
        A4: snap.a4_mean_prb_pct != null ? snap.a4_mean_prb_pct.toFixed(2) : '',
        A5: snap.a5_sleeping_cells,
        A6: snap.a6_replay_traffic_gb != null ? snap.a6_replay_traffic_gb.toFixed(2) : undefined,
        A7:
          snap.a7_replay_unplanned_incidents != null
            ? String(snap.a7_replay_unplanned_incidents)
            : undefined,
      };

      setAnswers((prev) =>
        prev.map((item) => {
          const nextVal = computed[item.key];
          if (nextVal === undefined || nextVal === '') return item;
          const isFirst = item.firstEnteredIso === null;
          if (isFirst) {
            appendLog('ANSWER', `${item.key} recorded = ${nextVal} (first entry at ${iso})`);
          }
          return {
            ...item,
            value: nextVal,
            firstEnteredIso: item.firstEnteredIso ?? iso,
            firstEnteredElapsedMs: item.firstEnteredElapsedMs ?? elapsed,
            autoFilled: true,
          };
        })
      );
    },
    [appendLog]
  );

  const handleEditAnswer = (key: AnswerKey, newValue: string) => {
    const now = Date.now();
    const iso = new Date(now).toISOString();
    const elapsed = now - pageLoadTimeRef.current;

    setAnswers((prev) =>
      prev.map((item) => {
        if (item.key !== key) return item;
        const isFirst = item.firstEnteredIso === null && newValue.trim() !== '';
        if (isFirst) {
          appendLog('ANSWER', `${key} manually entered = ${newValue} (first entry at ${iso})`);
        }
        return {
          ...item,
          value: newValue,
          firstEnteredIso: item.firstEnteredIso ?? (newValue.trim() ? iso : null),
          firstEnteredElapsedMs: item.firstEnteredElapsedMs ?? (newValue.trim() ? elapsed : null),
          autoFilled: false,
        };
      })
    );
  };

  // Queries
  const filesQuery = useQuery({
    queryKey: ['files'],
    queryFn: api.getFiles,
  });

  const hasRunDone =
    hasCompletedRun || ((progress?.run_id ?? 0) > 0 && progress?.phase === 'done');

  const overviewQuery = useQuery({
    queryKey: ['overview'],
    queryFn: api.getOverview,
    enabled: hasRunDone,
    retry: 1,
  });

  const incidentsQuery = useQuery({
    queryKey: ['incidents'],
    queryFn: () => api.getIncidents(),
    enabled: Boolean(overviewQuery.data),
  });

  const sleepingQuery = useQuery({
    queryKey: ['sleeping'],
    queryFn: api.getSleeping,
    enabled: Boolean(overviewQuery.data),
  });

  const rulesQuery = useQuery({
    queryKey: ['rules'],
    queryFn: api.getRules,
  });

  const heatmapQuery = useQuery({
    queryKey: ['heatmap', heatmapMetric],
    queryFn: () => api.getHeatmap(heatmapMetric),
    enabled: Boolean(overviewQuery.data) && tabIndex === 2,
  });

  useEffect(() => {
    if (overviewQuery.data) {
      syncComputedAnswers(overviewQuery.data.answers);
      setWorkerCount(overviewQuery.data.workers_used);
    }
  }, [overviewQuery.data, syncComputedAnswers]);

  // SSE Live Progress Stream
  useEffect(() => {
    const es = new EventSource('/api/stream');
    es.onopen = () => setSseConnected(true);
    es.onerror = () => setSseConnected(false);
    es.addEventListener('progress', (event: MessageEvent) => {
      try {
        const data = JSON.parse(event.data) as PipelineProgress;
        setProgress(data);

        const dedupeKey = `${data.run_id}:${data.phase}:${data.rows_finalised}:${data.message}`;
        if (!seenProgressKeyRef.current.has(dedupeKey)) {
          seenProgressKeyRef.current.add(dedupeKey);
          if (data.phase !== 'streaming' || data.rows_read === 0) {
            appendLog('PIPELINE', `[Run #${data.run_id} · ${data.phase}] ${data.message}`);
          }
        }

        if (data.phase === 'done') {
          setHasCompletedRun(true);
          if (data.answers) {
            syncComputedAnswers(data.answers);
          }
          queryClient.invalidateQueries({ queryKey: ['overview'] });
          queryClient.invalidateQueries({ queryKey: ['incidents'] });
          queryClient.invalidateQueries({ queryKey: ['sleeping'] });
          queryClient.invalidateQueries({ queryKey: ['heatmap'] });
          queryClient.invalidateQueries({ queryKey: ['rules'] });
        }
      } catch {
        // ignore malformed SSE payload
      }
    });

    return () => {
      es.close();
    };
  }, [appendLog, queryClient, syncComputedAnswers]);

  // Mutations
  const runMutation = useMutation({
    mutationFn: api.runPipeline,
    onSuccess: (overview) => {
      setHasCompletedRun(true);
      setLastDiff(null);
      setLateStats(null);
      setScenarios([]);
      queryClient.setQueryData(['overview'], overview);
      syncComputedAnswers(overview.answers);
      void queryClient.invalidateQueries({ queryKey: ['incidents'] });
      void queryClient.invalidateQueries({ queryKey: ['sleeping'] });
      void queryClient.invalidateQueries({ queryKey: ['heatmap'] });
      void queryClient.invalidateQueries({ queryKey: ['rules'] });
    },
    onError: (err: Error) => {
      appendLog('SYSTEM', `Run error: ${err.message}`);
    },
  });

  const replayMutation = useMutation({
    mutationFn: api.postReplay,
    onSuccess: (res) => {
      setHasCompletedRun(true);
      queryClient.setQueryData(['overview'], res.overview);
      if (res.overview.answers.a6_replay_traffic_gb != null) {
        setLastDiff(res.diff);
        appendLog(
          'REPLAY',
          `Replay complete (${res.diff.rule_version}): A6=${res.diff.replay_a6_gb.toFixed(
            2
          )} GB, A7=${res.diff.replay_a7_unplanned}`
        );
      }
      syncComputedAnswers(res.overview.answers);
      void queryClient.invalidateQueries({ queryKey: ['incidents'] });
      void queryClient.invalidateQueries({ queryKey: ['sleeping'] });
      void queryClient.invalidateQueries({ queryKey: ['heatmap'] });
      void queryClient.invalidateQueries({ queryKey: ['rules'] });
    },
    onError: (err: Error) => {
      appendLog('SYSTEM', `Replay error: ${err.message}`);
    },
  });

  const applyLateMutation = useMutation({
    mutationFn: api.applyLate,
    onSuccess: (res) => {
      setHasCompletedRun(true);
      queryClient.setQueryData(['overview'], res.overview);
      setLastDiff(res.diff);
      setLateStats(res.late_stats);
      setScenarios(res.scenarios);
      appendLog(
        'REPLAY',
        `Applied kpi_late.csv (${res.late_stats.filled_slots} filled, ${res.late_stats.replaced_slots} replaced): A6=${res.diff.replay_a6_gb.toFixed(
          2
        )} GB, A7=${res.diff.replay_a7_unplanned}`
      );
      syncComputedAnswers(res.overview.answers);
      void queryClient.invalidateQueries({ queryKey: ['incidents'] });
      void queryClient.invalidateQueries({ queryKey: ['sleeping'] });
      void queryClient.invalidateQueries({ queryKey: ['heatmap'] });
      void queryClient.invalidateQueries({ queryKey: ['rules'] });
    },
    onError: (err: Error) => {
      appendLog('SYSTEM', `Late apply error: ${err.message}`);
    },
  });

  const handleUploadFile = async (kind: UploadCsvKind, file: File) => {
    const status = await api.uploadCsvFile(kind, file);
    queryClient.setQueryData(['files'], status);
    appendLog('SYSTEM', `Uploaded ${file.name} -> ${kind} (${file.size.toLocaleString()} bytes)`);
  };

  const handleRerunBaseline = () => {
    if (!filesQuery.data?.ready_to_run) {
      setTabIndex(4);
      appendLog('SYSTEM', 'Upload kpi_5min.csv before starting the pipeline.');
      return;
    }
    const baseRules: RuleSet | undefined = rulesQuery.data
      ? { ...rulesQuery.data, workers: workerCount }
      : undefined;
    runMutation.mutate({ workers: workerCount, rules: baseRules });
  };

  const handleInspectMap = (siteId: string, startSlot: number, endSlot: number) => {
    setMapFocus({ siteFilter: siteId, range: [startSlot, endSlot] });
    setTabIndex(2);
  };

  const totalSlots = overviewQuery.data?.time_bounds.total_slots ?? 0;
  const cellCount = heatmapQuery.data?.cells.length ?? 0;
  const confirmedSleepingCount =
    sleepingQuery.data?.filter((s) => s.is_sleeping).length ?? 0;
  const isBusy =
    runMutation.isPending || replayMutation.isPending || applyLateMutation.isPending;

  return (
    <Box sx={{ minHeight: '100vh', bgcolor: 'background.default', pb: 4 }}>
      <PipelineStatusBar
        progress={progress}
        sseConnected={sseConnected}
        workerCount={workerCount}
        onWorkerCountChange={setWorkerCount}
        onRerunBaseline={handleRerunBaseline}
        onOpenReplayTab={() => setTabIndex(4)}
        isReplaying={isBusy}
      />

      <Container maxWidth={false} sx={{ px: { xs: 1.5, md: 3 }, mt: 2 }}>
        <Box sx={{ borderBottom: 1, borderColor: 'divider', mb: 2 }}>
          <Tabs
            value={tabIndex}
            onChange={(_, v) => setTabIndex(v)}
            variant="scrollable"
            scrollButtons="auto"
          >
            <Tab icon={<DashboardIcon fontSize="small" />} iconPosition="start" label="Overview & Answers (A1–A7)" />
            <Tab
              icon={<WarningIcon fontSize="small" />}
              iconPosition="start"
              label={`Incidents (${incidentsQuery.data?.length ?? 0})`}
            />
            <Tab
              icon={<GridOnIcon fontSize="small" />}
              iconPosition="start"
              label={cellCount > 0 ? `Cell Map (${cellCount} × ${totalSlots})` : 'Cell Map'}
            />
            <Tab
              icon={<NightsStayIcon fontSize="small" />}
              iconPosition="start"
              label={`Sleeping Cells (${confirmedSleepingCount})`}
            />
            <Tab icon={<TuneIcon fontSize="small" />} iconPosition="start" label="Uploads, Replay & Audit" />
          </Tabs>
        </Box>

        {/* When awaiting initial runtime CSV upload, show the upload workspace directly */}
        {!overviewQuery.data && tabIndex !== 4 && (
          <RuntimeUploadPanel
            files={filesQuery.data ?? null}
            isBusy={isBusy}
            onUploadFile={handleUploadFile}
            onRunPipeline={handleRerunBaseline}
          />
        )}

        {(overviewQuery.isError ||
          runMutation.isError ||
          replayMutation.isError ||
          applyLateMutation.isError) && (
          <Alert severity="error" sx={{ mb: 2 }}>
            {(
              (runMutation.error ||
                replayMutation.error ||
                applyLateMutation.error ||
                overviewQuery.error) as Error
            )?.message}
          </Alert>
        )}

        {overviewQuery.isLoading && hasRunDone && (
          <Box sx={{ display: 'flex', alignItems: 'center', gap: 2, py: 4, justifyContent: 'center' }}>
            <CircularProgress size={24} />
            <span>Loading pipeline summary...</span>
          </Box>
        )}

        <ErrorBoundary>
          {tabIndex === 0 && (
            <OverviewAnswersTab
              overview={overviewQuery.data ?? null}
              answers={answers}
              onEditAnswer={handleEditAnswer}
              logs={logs}
              onClearLogs={() => setLogs([])}
            />
          )}

          {tabIndex === 1 && (
            <IncidentsTab
              incidents={incidentsQuery.data ?? []}
              totalSlots={totalSlots}
              useIst={useIst}
              onToggleIst={setUseIst}
              onInspectMap={handleInspectMap}
            />
          )}

          {tabIndex === 2 && (
            <CellMapTab
              heatmap={heatmapQuery.data ?? null}
              metric={heatmapMetric}
              onMetricChange={setHeatmapMetric}
              useIst={useIst}
              onToggleIst={setUseIst}
              initialFocus={mapFocus}
              incidents={incidentsQuery.data ?? []}
              sleepingSuspects={sleepingQuery.data ?? []}
            />
          )}

          {tabIndex === 3 && (
            <SleepingCellsTab
              suspects={sleepingQuery.data ?? []}
              rules={rulesQuery.data ?? null}
              totalSlots={totalSlots}
              useIst={useIst}
              onInspectMap={handleInspectMap}
            />
          )}

          {tabIndex === 4 && (
            <ReplayAuditTab
              currentRules={rulesQuery.data ?? null}
              audit={overviewQuery.data?.audit ?? null}
              lastDiff={lastDiff}
              files={filesQuery.data ?? null}
              lateStats={lateStats}
              scenarios={scenarios}
              hasBaseline={Boolean(overviewQuery.data)}
              isBusy={isBusy}
              onUploadFile={handleUploadFile}
              onRunPipeline={handleRerunBaseline}
              onReplay={(rules) => replayMutation.mutate({ rules, is_replay: true })}
              onApplyLate={(minDown) => applyLateMutation.mutate(minDown)}
            />
          )}
        </ErrorBoundary>
      </Container>
    </Box>
  );
};

export default App;
