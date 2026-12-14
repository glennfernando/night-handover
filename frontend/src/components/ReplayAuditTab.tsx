import React, { useEffect, useState } from 'react';
import {
  Alert,
  Box,
  Button,
  Checkbox,
  Chip,
  Divider,
  FormControlLabel,
  Grid2 as Grid,
  MenuItem,
  Paper,
  Select,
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
import ReplayIcon from '@mui/icons-material/Replay';
import FactCheckIcon from '@mui/icons-material/FactCheck';
import DownloadIcon from '@mui/icons-material/Download';
import BoltIcon from '@mui/icons-material/Bolt';
import { RuntimeUploadPanel } from './RuntimeUploadPanel';
import { api, type UploadCsvKind } from '../api';
import type {
  DataAuditReport,
  LateApplyStats,
  PrbOutOfRangePolicy,
  ReplayDiff,
  RuleSet,
  ScenarioMatrixEntry,
  UploadedFilesStatus,
} from '../types';

interface ReplayAuditTabProps {
  currentRules: RuleSet | null;
  audit: DataAuditReport | null;
  lastDiff: ReplayDiff | null;
  files: UploadedFilesStatus | null;
  lateStats: LateApplyStats | null;
  scenarios: ScenarioMatrixEntry[];
  hasBaseline: boolean;
  isBusy: boolean;
  onUploadFile: (kind: UploadCsvKind, file: File) => Promise<void>;
  onRunPipeline: () => void;
  onReplay: (rules: RuleSet) => void;
  onApplyLate: (minDownIntervals: number) => void;
}

export const ReplayAuditTab: React.FC<ReplayAuditTabProps> = ({
  currentRules,
  audit,
  lastDiff,
  files,
  lateStats,
  scenarios,
  hasBaseline,
  isBusy,
  onUploadFile,
  onRunPipeline,
  onReplay,
  onApplyLate,
}) => {
  const [draft, setDraft] = useState<RuleSet | null>(currentRules);
  const [lateThreshold, setLateThreshold] = useState<number>(3);

  useEffect(() => {
    if (currentRules) {
      setDraft(currentRules);
    }
  }, [currentRules]);

  const handleDownloadReceipt = async () => {
    const receipt = await api.getReceipt();
    const blob = new Blob([JSON.stringify(receipt, null, 2)], {
      type: 'application/json',
    });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `handover-receipt-run-${receipt.run_id}.json`;
    a.click();
    URL.revokeObjectURL(url);
  };

  return (
    <Stack spacing={2}>
      <RuntimeUploadPanel
        files={files}
        isBusy={isBusy}
        onUploadFile={onUploadFile}
        onRunPipeline={onRunPipeline}
      />

      {/* Section 14 Incremental Late Rows + 4-Scenario Matrix */}
      <Paper sx={{ p: 2.5 }}>
        <Stack
          direction="row"
          justifyContent="space-between"
          alignItems="center"
          flexWrap="wrap"
          gap={2}
          mb={2}
        >
          <Box>
            <Typography variant="subtitle1" fontWeight={700}>
              Section 14 Change Request: Incremental `kpi_late.csv` + Down Threshold
            </Typography>
            <Typography variant="caption" color="text.secondary">
              Applies uploaded `kpi_late.csv` to the persisted clean snapshot without re-reading `kpi_5min.csv`, and evaluates all 4 scenarios for A6/A7.
            </Typography>
          </Box>
          <Stack direction="row" spacing={1.5} alignItems="center">
            <TextField
              size="small"
              type="number"
              label="New min_down_intervals"
              value={lateThreshold}
              onChange={(e) => setLateThreshold(Math.max(1, Number(e.target.value)))}
              sx={{ width: 170 }}
            />
            <Button
              variant="contained"
              color="warning"
              startIcon={<BoltIcon />}
              disabled={!hasBaseline || !files?.kpi_late.present || isBusy}
              onClick={() => onApplyLate(lateThreshold)}
            >
              Apply Late Rows (A6/A7)
            </Button>
            <Button
              variant="outlined"
              startIcon={<DownloadIcon />}
              disabled={!hasBaseline}
              onClick={() => void handleDownloadReceipt()}
            >
              Download Receipt
            </Button>
          </Stack>
        </Stack>

        {lateStats && (
          <Stack direction="row" spacing={1} flexWrap="wrap" useFlexGap mb={2}>
            <Chip size="small" label={`Delimiter: ${lateStats.delimiter_detected}`} />
            <Chip size="small" label={`Read: ${lateStats.rows_read}`} />
            <Chip size="small" color="success" label={`Filled: ${lateStats.filled_slots}`} />
            <Chip size="small" color="info" label={`Replaced: ${lateStats.replaced_slots}`} />
            <Chip size="small" label={`Discarded (lower seq): ${lateStats.discarded_lower_seq}`} />
            <Chip
              size="small"
              color={lateStats.rejected_outside_window > 0 ? 'warning' : 'default'}
              label={`Outside Window: ${lateStats.rejected_outside_window}`}
            />
            {lateStats.scientific_notation_rows > 0 && (
              <Chip
                size="small"
                color="error"
                label={`Scientific Notation Flagged: ${lateStats.scientific_notation_rows}`}
              />
            )}
          </Stack>
        )}

        {scenarios.length > 0 && (
          <TableContainer>
            <Table size="small">
              <TableHead>
                <TableRow>
                  <TableCell>Scenario</TableCell>
                  <TableCell>Late Rows</TableCell>
                  <TableCell>Threshold</TableCell>
                  <TableCell>Clean (A1)</TableCell>
                  <TableCell>Traffic (GB)</TableCell>
                  <TableCell>Unplanned Inc</TableCell>
                  <TableCell>Planned Inc</TableCell>
                  <TableCell>Mean PRB (%)</TableCell>
                </TableRow>
              </TableHead>
              <TableBody>
                {scenarios.map((sc) => (
                  <TableRow key={sc.scenario} hover>
                    <TableCell>
                      <Typography variant="body2" fontWeight={600}>
                        {sc.scenario}
                      </Typography>
                    </TableCell>
                    <TableCell>{sc.late_rows_applied ? 'Yes' : 'No'}</TableCell>
                    <TableCell>{sc.min_down_intervals}</TableCell>
                    <TableCell>{sc.clean_readings.toLocaleString()}</TableCell>
                    <TableCell>{sc.traffic_gb.toFixed(2)}</TableCell>
                    <TableCell>{sc.unplanned_incidents}</TableCell>
                    <TableCell>{sc.planned_incidents}</TableCell>
                    <TableCell>{sc.mean_prb_pct != null ? sc.mean_prb_pct.toFixed(2) : '—'}</TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </TableContainer>
        )}
      </Paper>

      <Grid container spacing={2}>
        {/* Left: Full RuleSet Replay Editor */}
        <Grid size={{ xs: 12, lg: 7 }}>
          <Paper sx={{ p: 2.5 }}>
            <Stack direction="row" justifyContent="space-between" alignItems="center" mb={2}>
              <Box>
                <Typography variant="subtitle1" fontWeight={700}>
                  Full RuleSet Replay (Re-streams kpi_5min.csv)
                </Typography>
                <Typography variant="caption" color="text.secondary">
                  Modify rule parameters and re-stream `kpi_5min.csv` to compute A6 & A7 plus baseline diff
                </Typography>
              </Box>
              {draft && (
                <Button
                  variant="contained"
                  startIcon={<ReplayIcon />}
                  disabled={!files?.ready_to_run || isBusy}
                  onClick={() => onReplay(draft)}
                >
                  {isBusy ? 'Replaying...' : 'Run Full Replay'}
                </Button>
              )}
            </Stack>

            {lastDiff && (
              <Alert severity="info" sx={{ mb: 2 }}>
                <strong>Diff ({lastDiff.rule_version}):</strong>{' '}
                Traffic A6 = <strong>{lastDiff.replay_a6_gb.toFixed(2)} GB</strong>
                {lastDiff.delta_traffic_gb != null &&
                  ` (Δ ${lastDiff.delta_traffic_gb >= 0 ? '+' : ''}${lastDiff.delta_traffic_gb.toFixed(2)} GB vs A2)`}{' '}
                · Unplanned A7 = <strong>{lastDiff.replay_a7_unplanned}</strong>
                {lastDiff.delta_unplanned != null &&
                  ` (Δ ${lastDiff.delta_unplanned >= 0 ? '+' : ''}${lastDiff.delta_unplanned} vs A3)`}
              </Alert>
            )}

            {draft && (
              <Grid container spacing={2}>
                <Grid size={{ xs: 12, sm: 6 }}>
                  <TextField
                    fullWidth
                    size="small"
                    label="RuleSet Version Tag"
                    value={draft.version}
                    onChange={(e) => setDraft({ ...draft, version: e.target.value })}
                  />
                </Grid>
                <Grid size={{ xs: 6, sm: 3 }}>
                  <TextField
                    fullWidth
                    size="small"
                    type="number"
                    label="Workers (N)"
                    value={draft.workers}
                    onChange={(e) =>
                      setDraft({ ...draft, workers: Math.max(1, Number(e.target.value)) })
                    }
                  />
                </Grid>
                <Grid size={{ xs: 6, sm: 3 }}>
                  <TextField
                    fullWidth
                    size="small"
                    type="number"
                    label="Late Window (secs)"
                    value={draft.late_window_secs}
                    onChange={(e) =>
                      setDraft({ ...draft, late_window_secs: Math.max(0, Number(e.target.value)) })
                    }
                  />
                </Grid>

                <Grid size={{ xs: 6, sm: 4 }}>
                  <TextField
                    fullWidth
                    size="small"
                    type="number"
                    label="Min Down Intervals (R5)"
                    value={draft.min_down_intervals}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        min_down_intervals: Math.max(1, Number(e.target.value)),
                      })
                    }
                  />
                </Grid>
                <Grid size={{ xs: 6, sm: 4 }}>
                  <TextField
                    fullWidth
                    size="small"
                    type="number"
                    label="Down Avail Threshold (R4)"
                    value={draft.down_avail_threshold}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        down_avail_threshold: Math.max(0, Number(e.target.value)),
                      })
                    }
                  />
                </Grid>
                <Grid size={{ xs: 12, sm: 4 }}>
                  <TextField
                    fullWidth
                    size="small"
                    type="number"
                    label="dl_bytes Multiplier"
                    inputProps={{ step: 'any' }}
                    value={draft.dl_bytes_multiplier}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        dl_bytes_multiplier: Number(e.target.value) || 1.0,
                      })
                    }
                  />
                </Grid>

                <Grid size={{ xs: 6, sm: 4 }}>
                  <TextField
                    fullWidth
                    size="small"
                    type="number"
                    label="PRB Scale"
                    inputProps={{ step: 'any' }}
                    value={draft.prb_scale}
                    onChange={(e) =>
                      setDraft({ ...draft, prb_scale: Number(e.target.value) || 1.0 })
                    }
                  />
                </Grid>
                <Grid size={{ xs: 6, sm: 4 }}>
                  <Select
                    fullWidth
                    size="small"
                    value={draft.prb_out_of_range}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        prb_out_of_range: e.target.value as PrbOutOfRangePolicy,
                      })
                    }
                  >
                    <MenuItem value="drop">PRB Out-of-Range: Drop</MenuItem>
                    <MenuItem value="clamp">PRB Out-of-Range: Clamp</MenuItem>
                    <MenuItem value="keep">PRB Out-of-Range: Keep</MenuItem>
                  </Select>
                </Grid>
                <Grid size={{ xs: 6, sm: 4 }}>
                  <TextField
                    fullWidth
                    size="small"
                    type="number"
                    label="Sleeping Min Intervals"
                    value={draft.sleeping_min_intervals}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        sleeping_min_intervals: Math.max(1, Number(e.target.value)),
                      })
                    }
                  />
                </Grid>
                <Grid size={{ xs: 6, sm: 4 }}>
                  <TextField
                    fullWidth
                    size="small"
                    type="number"
                    label="Min Sleeping Confidence (0–1)"
                    inputProps={{ step: 0.01, min: 0, max: 1 }}
                    value={draft.sleeping_min_confidence}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        sleeping_min_confidence: Math.min(1, Math.max(0, Number(e.target.value))),
                      })
                    }
                  />
                </Grid>

                <Grid size={{ xs: 12 }}>
                  <Stack direction="row" flexWrap="wrap" gap={2}>
                    <FormControlLabel
                      control={
                        <Checkbox
                          checked={draft.merge_adjacent_incidents}
                          onChange={(e) =>
                            setDraft({ ...draft, merge_adjacent_incidents: e.target.checked })
                          }
                        />
                      }
                      label="Merge adjacent (touching) site incidents"
                    />
                    <FormControlLabel
                      control={
                        <Checkbox
                          checked={draft.maintenance_boundary_inclusive}
                          onChange={(e) =>
                            setDraft({ ...draft, maintenance_boundary_inclusive: e.target.checked })
                          }
                        />
                      }
                      label="Inclusive maintenance bounds"
                    />
                    <FormControlLabel
                      control={
                        <Checkbox
                          checked={draft.include_unknown_cells}
                          onChange={(e) =>
                            setDraft({ ...draft, include_unknown_cells: e.target.checked })
                          }
                        />
                      }
                      label="Include unknown cells"
                    />
                    <FormControlLabel
                      control={
                        <Checkbox
                          checked={draft.include_post_decommission}
                          onChange={(e) =>
                            setDraft({ ...draft, include_post_decommission: e.target.checked })
                          }
                        />
                      }
                      label="Include post-decommissioned rows"
                    />
                  </Stack>
                </Grid>
              </Grid>
            )}
          </Paper>
        </Grid>

        {/* Right: Data Audit Report */}
        <Grid size={{ xs: 12, lg: 5 }}>
          <Paper sx={{ p: 2.5, height: '100%' }}>
            <Stack direction="row" spacing={1} alignItems="center" mb={1.5}>
              <FactCheckIcon color="primary" />
              <Typography variant="subtitle1" fontWeight={700}>
                Data Audit & Dictionary Verification (M1)
              </Typography>
            </Stack>

            {audit ? (
              <Stack spacing={1.5}>
                <Grid container spacing={1}>
                  {[
                    ['Rows Read', audit.rows_read.toLocaleString()],
                    ['Malformed Skipped', audit.malformed_rows.toLocaleString()],
                    ['Clean Readings (A1)', audit.clean_readings.toLocaleString()],
                    ['Duplicates Dropped', audit.duplicates_dropped.toLocaleString()],
                    ['Late Rows Seen', audit.late_rows_seen.toLocaleString()],
                    ['Late Rule Violations', audit.late_rule_violations.toLocaleString()],
                    ['Counter Restarts', audit.counter_restarts.toLocaleString()],
                    ['Unknown Cell Rows', audit.unknown_cell_rows.toLocaleString()],
                    ['Post-Decomm Rows', audit.post_decomm_rows.toLocaleString()],
                    ['Sci-Notation Rows', audit.scientific_notation_rows.toLocaleString()],
                  ].map(([label, val]) => (
                    <Grid key={label} size={{ xs: 6 }}>
                      <Box sx={{ p: 1, bgcolor: '#0f172a', borderRadius: 1 }}>
                        <Typography variant="caption" color="text.secondary" display="block">
                          {label}
                        </Typography>
                        <Typography variant="body2" fontWeight={700} fontFamily="monospace">
                          {val}
                        </Typography>
                      </Box>
                    </Grid>
                  ))}
                </Grid>

                <Divider />

                <Typography variant="subtitle2" fontWeight={700}>
                  Automated Audit Findings
                </Typography>
                <Stack spacing={1}>
                  {audit.dictionary_findings.map((finding, idx) => (
                    <Alert key={idx} severity="success" variant="outlined" sx={{ py: 0.5 }}>
                      <Typography variant="caption">{finding}</Typography>
                    </Alert>
                  ))}
                </Stack>
              </Stack>
            ) : (
              <Typography color="text.secondary">
                Upload CSV files and run the pipeline to generate the Data Audit profile.
              </Typography>
            )}
          </Paper>
        </Grid>
      </Grid>
    </Stack>
  );
};
