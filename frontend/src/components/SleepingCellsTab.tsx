import React, { useEffect, useState } from 'react';
import {
  Box,
  Button,
  Chip,
  Divider,
  Grid2 as Grid,
  Paper,
  Stack,
  Typography,
} from '@mui/material';
import { LineChart, SparkLineChart } from '@mui/x-charts';
import MapIcon from '@mui/icons-material/Map';
import NightsStayIcon from '@mui/icons-material/NightsStay';
import type { RuleSet, SleepingSuspect } from '../types';
import { formatTimestamp } from '../api';

interface SleepingCellsTabProps {
  suspects: SleepingSuspect[];
  rules: RuleSet | null;
  totalSlots: number;
  useIst: boolean;
  onInspectMap: (siteId: string, startSlot: number, endSlot: number) => void;
}

export const SleepingCellsTab: React.FC<SleepingCellsTabProps> = ({
  suspects,
  rules,
  totalSlots,
  useIst,
  onInspectMap,
}) => {
  const [selectedId, setSelectedId] = useState<string | null>(null);

  useEffect(() => {
    if (suspects.length > 0 && !suspects.some((s) => s.cell_id === selectedId)) {
      const firstConfirmed = suspects.find((s) => s.is_sleeping) ?? suspects[0];
      setSelectedId(firstConfirmed.cell_id);
    }
  }, [suspects, selectedId]);

  const active = suspects.find((s) => s.cell_id === selectedId) ?? suspects[0] ?? null;
  const sleepingCount = suspects.filter((s) => s.is_sleeping).length;
  const weakCount = suspects.length - sleepingCount;
  const minConfPct = Math.round((rules?.sleeping_min_confidence ?? 0.9) * 100);

  if (suspects.length === 0) {
    return (
      <Paper sx={{ p: 4, textAlign: 'center' }}>
        <NightsStayIcon color="primary" sx={{ fontSize: 40, mb: 1 }} />
        <Typography variant="h6">No Sleeping Cell Suspects Detected</Typography>
        <Typography variant="body2" color="text.secondary" sx={{ mt: 0.5 }}>
          All active cells carrying normal Day-1 baseline traffic remained within expected peer
          ranges on Day 2.
        </Typography>
      </Paper>
    );
  }

  return (
    <Grid container spacing={2}>
      {/* Left: Ranked Suspect List */}
      <Grid size={{ xs: 12, lg: 4 }}>
        <Stack spacing={1.5}>
          <Paper sx={{ p: 1.5 }}>
            <Typography variant="subtitle2" fontWeight={700}>
              Sleeping Cells ({sleepingCount}) · Weak Confidence ({weakCount})
            </Typography>
            <Typography variant="caption" color="text.secondary">
              Only suspects with confidence &gt; {minConfPct}% (avail_sec ≥{' '}
              {rules?.sleeping_min_avail_sec ?? 295}) are classified as Sleeping Cells; all others
              are marked Weak Confidence.
            </Typography>
          </Paper>

          {suspects.map((s, idx) => {
            const isSelected = active?.cell_id === s.cell_id;
            const confPct = Math.round(s.confidence * 100);
            return (
              <Paper
                key={s.cell_id}
                onClick={() => setSelectedId(s.cell_id)}
                sx={{
                  p: 2,
                  cursor: 'pointer',
                  borderColor: isSelected ? '#38bdf8' : undefined,
                  bgcolor: isSelected ? 'rgba(56, 189, 248, 0.08)' : undefined,
                  opacity: s.is_sleeping ? 1 : 0.85,
                }}
              >
                <Stack direction="row" justifyContent="space-between" alignItems="center" gap={1}>
                  <Stack direction="row" spacing={1} alignItems="center">
                    <Chip
                      size="small"
                      label={`#${idx + 1}`}
                      color={s.is_sleeping ? 'warning' : 'default'}
                    />
                    <Typography variant="subtitle2" fontWeight={700}>
                      {s.cell_id}
                    </Typography>
                  </Stack>
                  {s.is_sleeping ? (
                    <Chip
                      size="small"
                      color="error"
                      label={`Sleeping Cell (${confPct}%)`}
                    />
                  ) : (
                    <Chip
                      size="small"
                      color="default"
                      variant="outlined"
                      label={`Weak Confidence (${confPct}%)`}
                    />
                  )}
                </Stack>

                <Typography variant="caption" color="text.secondary" display="block" sx={{ mt: 0.5 }}>
                  Site {s.site_id} · {s.vendor} · {s.cluster} · {s.band_mhz} MHz
                </Typography>

                <Stack direction="row" justifyContent="space-between" alignItems="center" sx={{ mt: 1 }}>
                  <Box>
                    <Typography variant="caption" color="text.secondary" display="block">
                      Lost Est:{' '}
                      <strong style={{ color: s.is_sleeping ? '#f59e0b' : '#94a3b8' }}>
                        {s.expected_lost_mb.toFixed(1)} MB
                      </strong>
                    </Typography>
                    <Typography variant="caption" color="text.secondary" display="block">
                      Duration: <strong>{s.duration_mins} min</strong> · Avail:{' '}
                      <strong>{s.avg_avail_sec}s</strong>
                    </Typography>
                  </Box>
                  {s.curve.length > 0 && (
                    <Box sx={{ width: 110, height: 36 }}>
                      <SparkLineChart
                        data={s.curve.map((p) => p.actual_mb)}
                        height={36}
                        colors={[s.is_sleeping ? '#f59e0b' : '#94a3b8']}
                      />
                    </Box>
                  )}
                </Stack>
              </Paper>
            );
          })}
        </Stack>
      </Grid>

      {/* Right: Evidence Chart & Metrics */}
      <Grid size={{ xs: 12, lg: 8 }}>
        {active && (
          <Paper sx={{ p: 2.5 }}>
            <Stack
              direction="row"
              justifyContent="space-between"
              alignItems="flex-start"
              flexWrap="wrap"
              gap={1}
            >
              <Box>
                <Stack direction="row" spacing={1} alignItems="center">
                  <Typography variant="h6" fontWeight={700}>
                    Evidence Profile — {active.cell_id}
                  </Typography>
                  <Chip
                    size="small"
                    color={active.is_sleeping ? 'error' : 'default'}
                    variant={active.is_sleeping ? 'filled' : 'outlined'}
                    label={`${active.confidence_tier} (${Math.round(active.confidence * 100)}%)`}
                  />
                </Stack>
                <Typography variant="body2" color="text.secondary">
                  Silent Span: {formatTimestamp(active.start_utc, useIst)} →{' '}
                  {formatTimestamp(active.end_utc, useIst)} ({active.duration_mins} mins)
                </Typography>
              </Box>
              <Button
                size="small"
                variant="contained"
                startIcon={<MapIcon />}
                onClick={() =>
                  onInspectMap(
                    active.site_id,
                    Math.max(0, active.start_slot - 24),
                    Math.min(Math.max(1, totalSlots), active.end_slot + 24)
                  )
                }
              >
                Inspect on Cell Map
              </Button>
            </Stack>

            <Divider sx={{ my: 2 }} />

            <Grid container spacing={2} sx={{ mb: 2 }}>
              <Grid size={{ xs: 6, sm: 3 }}>
                <Paper sx={{ p: 1.5, bgcolor: '#0f172a' }}>
                  <Typography variant="caption" color="text.secondary">
                    Avg avail_sec
                  </Typography>
                  <Typography variant="h6" color="success.main" fontWeight={700}>
                    {active.avg_avail_sec}s
                  </Typography>
                </Paper>
              </Grid>
              <Grid size={{ xs: 6, sm: 3 }}>
                <Paper sx={{ p: 1.5, bgcolor: '#0f172a' }}>
                  <Typography variant="caption" color="text.secondary">
                    Avg rrc_conn
                  </Typography>
                  <Typography variant="h6" color="warning.main" fontWeight={700}>
                    {active.avg_rrc_conn}
                  </Typography>
                </Paper>
              </Grid>
              <Grid size={{ xs: 6, sm: 3 }}>
                <Paper sx={{ p: 1.5, bgcolor: '#0f172a' }}>
                  <Typography variant="caption" color="text.secondary">
                    Avg call_attempts
                  </Typography>
                  <Typography variant="h6" color="warning.main" fontWeight={700}>
                    {active.avg_call_attempts}
                  </Typography>
                </Paper>
              </Grid>
              <Grid size={{ xs: 6, sm: 3 }}>
                <Paper sx={{ p: 1.5, bgcolor: '#0f172a' }}>
                  <Typography variant="caption" color="text.secondary">
                    Expected Volume Lost
                  </Typography>
                  <Typography variant="h6" color="error.main" fontWeight={700}>
                    {active.expected_lost_mb.toFixed(1)} MB
                  </Typography>
                </Paper>
              </Grid>
            </Grid>

            <Typography variant="subtitle2" fontWeight={700} gutterBottom>
              Day 2 Actual vs. Day 1 Self-Baseline vs. Cluster/Band Peer Median (MB)
            </Typography>
            {active.curve.length > 0 ? (
              <LineChart
                height={340}
                xAxis={[
                  {
                    scaleType: 'point',
                    data: active.curve.map((_, i) => i),
                    valueFormatter: (idx) => active.curve[Number(idx)]?.time_label ?? String(idx),
                    tickLabelStyle: { fontSize: 10, fill: '#94a3b8' },
                  },
                ]}
                yAxis={[{ label: 'Volume (MB)' }]}
                series={[
                  {
                    id: 'baseline',
                    label: 'Day-1 Self Baseline (MB)',
                    data: active.curve.map((p) => p.baseline_mb),
                    color: '#38bdf8',
                    showMark: false,
                  },
                  {
                    id: 'peer',
                    label: 'Cluster/Band Peer Median (MB)',
                    data: active.curve.map((p) => p.peer_median_mb),
                    color: '#a78bfa',
                    showMark: false,
                  },
                  {
                    id: 'actual',
                    label: 'Day-2 Actual Volume (MB)',
                    data: active.curve.map((p) => p.actual_mb),
                    color: '#ef4444',
                    showMark: false,
                    area: active.curve.length > 1,
                  },
                ]}
                grid={{ horizontal: true, vertical: true }}
                margin={{ left: 56, right: 24, top: 36, bottom: 32 }}
              />
            ) : (
              <Typography color="text.secondary">No curve points available.</Typography>
            )}
          </Paper>
        )}
      </Grid>
    </Grid>
  );
};
