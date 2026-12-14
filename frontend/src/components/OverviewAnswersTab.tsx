import React from 'react';
import {
  Box,
  Button,
  Chip,
  Grid2 as Grid,
  Paper,
  Stack,
  Table,
  TableBody,
  TableCell,
  TableContainer,
  TableHead,
  TableRow,
  TextField,
  Typography,
} from '@mui/material';
import { BarChart, LineChart } from '@mui/x-charts';
import TerminalIcon from '@mui/icons-material/Terminal';
import AccessTimeIcon from '@mui/icons-material/AccessTime';
import DeleteSweepIcon from '@mui/icons-material/DeleteSweep';
import type { AnswerEntry, AnswerKey, ConsoleLogEntry, OverviewResponse } from '../types';
import { formatElapsed } from '../api';

interface OverviewAnswersTabProps {
  overview: OverviewResponse | null;
  answers: AnswerEntry[];
  onEditAnswer: (key: AnswerKey, newValue: string) => void;
  logs: ConsoleLogEntry[];
  onClearLogs: () => void;
}

export const OverviewAnswersTab: React.FC<OverviewAnswersTabProps> = ({
  overview,
  answers,
  onEditAnswer,
  logs,
  onClearLogs,
}) => {
  const ans = overview?.answers;
  const hourly = overview?.hourly_series ?? [];
  const vendors = overview?.vendor_breakdown ?? [];

  const kpiCards = [
    {
      id: 'A1',
      title: 'Clean Readings',
      value: ans ? ans.a1_clean_readings.toLocaleString() : '—',
      sub: overview ? `Read ${overview.audit.rows_read.toLocaleString()} · Dups -${overview.audit.duplicates_dropped.toLocaleString()}` : 'Waiting for stream...',
      color: '#38bdf8',
    },
    {
      id: 'A2',
      title: 'Total Traffic (48h)',
      value: ans ? `${ans.a2_total_traffic_gb.toFixed(2)} GB` : '—',
      sub: overview ? `Counter restarts: ${overview.audit.counter_restarts}` : '1 GB = 10⁹ bytes',
      color: '#22c55e',
    },
    {
      id: 'A3',
      title: 'Unplanned Incidents',
      value: ans ? String(ans.a3_unplanned_incidents) : '—',
      sub: ans ? `${ans.planned_incidents} planned · ${ans.total_incidents} total` : 'R4 + R5 + R6',
      color: '#ef4444',
    },
    {
      id: 'A4',
      title: 'Mean PRB Utilization',
      value: ans?.a4_mean_prb_pct != null ? `${ans.a4_mean_prb_pct.toFixed(2)}%` : '—',
      sub: overview ? `${overview.audit.prb_non_empty_count.toLocaleString()} non-empty readings` : 'R7 empty excluded',
      color: '#a78bfa',
    },
    {
      id: 'A5',
      title: 'Sleeping Cells',
      value: ans ? (ans.a5_sleeping_cells || 'None') : '—',
      sub: 'Day 2 silent when normally busy',
      color: '#f59e0b',
    },
    {
      id: 'A6 / A7',
      title: 'Replay (Change Req)',
      value:
        ans?.a6_replay_traffic_gb != null
          ? `${ans.a6_replay_traffic_gb.toFixed(2)} GB / ${ans.a7_replay_unplanned_incidents ?? '—'} inc`
          : 'Not replayed',
      sub: ans ? `RuleSet: ${ans.rule_version}` : 'Configure in Replay tab',
      color: '#06b6d4',
    },
  ];

  return (
    <Stack spacing={2.5}>
      {/* Top KPI Cards */}
      <Grid container spacing={2}>
        {kpiCards.map((card) => (
          <Grid key={card.id} size={{ xs: 12, sm: 6, md: 4, lg: 2 }}>
            <Paper sx={{ p: 2, height: '100%' }}>
              <Stack direction="row" justifyContent="space-between" alignItems="center" mb={0.5}>
                <Chip
                  size="small"
                  label={card.id}
                  sx={{
                    bgcolor: `${card.color}22`,
                    color: card.color,
                    fontWeight: 700,
                    fontSize: '0.7rem',
                  }}
                />
              </Stack>
              <Typography variant="caption" color="text.secondary" display="block">
                {card.title}
              </Typography>
              <Typography
                variant="h6"
                fontWeight={700}
                sx={{
                  mt: 0.5,
                  color: '#f8fafc',
                  wordBreak: 'break-word',
                  fontSize: card.id === 'A5' ? '0.95rem' : '1.2rem',
                }}
              >
                {card.value}
              </Typography>
              <Typography variant="caption" color="text.secondary" sx={{ display: 'block', mt: 0.5 }}>
                {card.sub}
              </Typography>
            </Paper>
          </Grid>
        ))}
      </Grid>

      {/* MUI X Charts: 48h Traffic + PRB and Vendor Breakdown */}
      <Grid container spacing={2}>
        <Grid size={{ xs: 12, lg: 8 }}>
          <Paper sx={{ p: 2 }}>
            <Typography variant="subtitle2" fontWeight={700} gutterBottom>
              Network-Wide Hourly Traffic (GB) & Mean PRB (%) ({hourly.length}h)
            </Typography>
            {hourly.length > 0 ? (
              <LineChart
                height={290}
                xAxis={[
                  {
                    data: hourly.map((_, i) => i),
                    valueFormatter: (idx) => hourly[Number(idx)]?.label ?? String(idx),
                    scaleType: 'point',
                    tickLabelStyle: { fontSize: 10, fill: '#94a3b8' },
                  },
                ]}
                yAxis={[
                  { id: 'gbAxis', label: 'Traffic (GB)' },
                  { id: 'prbAxis', label: 'PRB (%)', min: 0, max: 100 },
                ]}
                series={[
                  {
                    id: 'traffic',
                    label: 'Traffic (GB)',
                    data: hourly.map((h) => h.traffic_gb),
                    yAxisId: 'gbAxis',
                    color: '#38bdf8',
                    showMark: hourly.length <= 2,
                    area: hourly.length > 1,
                  },
                  {
                    id: 'prb',
                    label: 'Mean PRB (%)',
                    data: hourly.map((h) => h.mean_prb),
                    yAxisId: 'prbAxis',
                    color: '#a78bfa',
                    showMark: hourly.length <= 2,
                  },
                ]}
                rightAxis="prbAxis"
                grid={{ horizontal: true }}
                margin={{ left: 56, right: 56, top: 32, bottom: 32 }}
              />
            ) : (
              <Box sx={{ height: 290, display: 'flex', alignItems: 'center', justifyContent: 'center' }}>
                <Typography color="text.secondary">Waiting for pipeline data...</Typography>
              </Box>
            )}
          </Paper>
        </Grid>

        <Grid size={{ xs: 12, lg: 4 }}>
          <Paper sx={{ p: 2 }}>
            <Typography variant="subtitle2" fontWeight={700} gutterBottom>
              Vendor Breakdown: Incidents & Traffic
            </Typography>
            {vendors.length > 0 ? (
              <BarChart
                height={290}
                xAxis={[
                  {
                    scaleType: 'band',
                    data: vendors.map((v) => v.vendor),
                  },
                ]}
                series={[
                  {
                    label: 'Unplanned Inc',
                    data: vendors.map((v) => v.unplanned_incidents),
                    color: '#ef4444',
                  },
                  {
                    label: 'Planned Inc',
                    data: vendors.map((v) => v.planned_incidents),
                    color: '#38bdf8',
                  },
                ]}
                grid={{ horizontal: true }}
                margin={{ left: 40, right: 20, top: 32, bottom: 32 }}
              />
            ) : (
              <Box sx={{ height: 290, display: 'flex', alignItems: 'center', justifyContent: 'center' }}>
                <Typography color="text.secondary">Waiting for vendor data...</Typography>
              </Box>
            )}
          </Paper>
        </Grid>
      </Grid>

      {/* Answers Panel (A1-A7) + Console Log */}
      <Grid container spacing={2}>
        <Grid size={{ xs: 12, lg: 7 }}>
          <Paper sx={{ p: 2 }}>
            <Stack direction="row" justifyContent="space-between" alignItems="center" mb={1.5}>
              <Stack direction="row" spacing={1} alignItems="center">
                <AccessTimeIcon color="primary" fontSize="small" />
                <Typography variant="subtitle2" fontWeight={700}>
                  Handover Answers Log (A1–A7)
                </Typography>
              </Stack>
              <Typography variant="caption" color="text.secondary">
                First-entry timestamp is locked on initial entry and never overwritten on edit
              </Typography>
            </Stack>

            <TableContainer>
              <Table size="small">
                <TableHead>
                  <TableRow>
                    <TableCell width={60}>ID</TableCell>
                    <TableCell>Metric</TableCell>
                    <TableCell width={240}>Answer Value</TableCell>
                    <TableCell width={190}>First Entry (ISO / Elapsed)</TableCell>
                  </TableRow>
                </TableHead>
                <TableBody>
                  {answers.map((entry) => (
                    <TableRow key={entry.key} hover>
                      <TableCell>
                        <Chip size="small" label={entry.key} color="primary" variant="outlined" />
                      </TableCell>
                      <TableCell>
                        <Typography variant="body2" fontWeight={500}>
                          {entry.label}
                        </Typography>
                      </TableCell>
                      <TableCell>
                        <TextField
                          size="small"
                          fullWidth
                          value={entry.value}
                          placeholder="Pending..."
                          onChange={(e) => onEditAnswer(entry.key, e.target.value)}
                          inputProps={{
                            'aria-label': `Answer ${entry.key}`,
                            style: { fontFamily: 'monospace', fontSize: 12 },
                          }}
                        />
                      </TableCell>
                      <TableCell>
                        {entry.firstEnteredIso ? (
                          <Stack spacing={0}>
                            <Typography variant="caption" fontFamily="monospace" color="success.main">
                              {entry.firstEnteredIso}
                            </Typography>
                            <Typography variant="caption" color="text.secondary">
                              +{formatElapsed(entry.firstEnteredElapsedMs ?? 0)}
                            </Typography>
                          </Stack>
                        ) : (
                          <Typography variant="caption" color="text.secondary">
                            Not entered yet
                          </Typography>
                        )}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </TableContainer>
          </Paper>
        </Grid>

        <Grid size={{ xs: 12, lg: 5 }}>
          <Paper sx={{ p: 2, height: '100%', display: 'flex', flexDirection: 'column' }}>
            <Stack direction="row" justifyContent="space-between" alignItems="center" mb={1}>
              <Stack direction="row" spacing={1} alignItems="center">
                <TerminalIcon color="primary" fontSize="small" />
                <Typography variant="subtitle2" fontWeight={700}>
                  Console Log (Mirrored to Browser DevTools)
                </Typography>
              </Stack>
              <Button size="small" startIcon={<DeleteSweepIcon />} onClick={onClearLogs}>
                Clear
              </Button>
            </Stack>
            <Box
              sx={{
                flexGrow: 1,
                minHeight: 280,
                maxHeight: 360,
                overflowY: 'auto',
                bgcolor: '#020617',
                border: '1px solid rgba(148, 163, 184, 0.2)',
                borderRadius: 1,
                p: 1.25,
                fontFamily: 'monospace',
                fontSize: 11.5,
                lineHeight: 1.5,
              }}
            >
              {logs.length === 0 ? (
                <Typography variant="caption" color="text.secondary" fontFamily="monospace">
                  Awaiting events...
                </Typography>
              ) : (
                logs.map((log) => (
                  <Box key={log.id} sx={{ mb: 0.5 }}>
                    <span style={{ color: '#64748b' }}>
                      [{log.isoTime.slice(11, 23)} +{formatElapsed(log.elapsedMs)}]
                    </span>{' '}
                    <span
                      style={{
                        color:
                          log.source === 'ANSWER'
                            ? '#22c55e'
                            : log.source === 'REPLAY'
                            ? '#f59e0b'
                            : '#38bdf8',
                        fontWeight: 700,
                      }}
                    >
                      [{log.source}]
                    </span>{' '}
                    <span style={{ color: '#e2e8f0' }}>{log.message}</span>
                  </Box>
                ))
              )}
            </Box>
          </Paper>
        </Grid>
      </Grid>
    </Stack>
  );
};
