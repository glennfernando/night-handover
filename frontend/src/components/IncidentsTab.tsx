import React, { useMemo, useState } from 'react';
import {
  Box,
  Button,
  Chip,
  Divider,
  Drawer,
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
  ToggleButton,
  ToggleButtonGroup,
  Typography,
} from '@mui/material';
import { BarChart } from '@mui/x-charts';
import MapIcon from '@mui/icons-material/Map';
import CloseIcon from '@mui/icons-material/Close';
import WarningAmberIcon from '@mui/icons-material/WarningAmber';
import EventAvailableIcon from '@mui/icons-material/EventAvailable';
import type { Incident } from '../types';
import { formatTimestamp } from '../api';

interface IncidentsTabProps {
  incidents: Incident[];
  totalSlots: number;
  useIst: boolean;
  onToggleIst: (ist: boolean) => void;
  onInspectMap: (siteId: string, startSlot: number, endSlot: number) => void;
}

export const IncidentsTab: React.FC<IncidentsTabProps> = ({
  incidents,
  totalSlots,
  useIst,
  onToggleIst,
  onInspectMap,
}) => {
  const [plannedFilter, setPlannedFilter] = useState<'all' | 'unplanned' | 'planned'>('all');
  const [siteQuery, setSiteQuery] = useState('');
  const [vendorFilter, setVendorFilter] = useState('ALL');
  const [selectedIncident, setSelectedIncident] = useState<Incident | null>(null);

  const vendors = useMemo(() => {
    const set = new Set(incidents.map((i) => i.vendor));
    return ['ALL', ...Array.from(set).sort()];
  }, [incidents]);

  const filtered = useMemo(() => {
    return incidents.filter((inc) => {
      if (plannedFilter === 'unplanned' && inc.planned) return false;
      if (plannedFilter === 'planned' && !inc.planned) return false;
      if (vendorFilter !== 'ALL' && inc.vendor !== vendorFilter) return false;
      if (siteQuery.trim()) {
        const q = siteQuery.trim().toLowerCase();
        const hit =
          inc.site_id.toLowerCase().includes(q) ||
          inc.id.toLowerCase().includes(q) ||
          inc.affected_cells.some((c) => c.toLowerCase().includes(q));
        if (!hit) return false;
      }
      return true;
    });
  }, [incidents, plannedFilter, vendorFilter, siteQuery]);

  const unplannedCount = useMemo(
    () => incidents.filter((i) => !i.planned).length,
    [incidents]
  );
  const plannedCount = incidents.length - unplannedCount;

  const topChartData = useMemo(() => {
    return [...filtered]
      .sort((a, b) => b.duration_mins - a.duration_mins)
      .slice(0, 12);
  }, [filtered]);

  return (
    <Stack spacing={2}>
      {/* Filters */}
      <Paper sx={{ p: 2 }}>
        <Stack direction="row" spacing={2} alignItems="center" flexWrap="wrap" useFlexGap>
          <ToggleButtonGroup
            size="small"
            exclusive
            value={plannedFilter}
            onChange={(_, v) => v && setPlannedFilter(v)}
          >
            <ToggleButton value="all">All ({incidents.length})</ToggleButton>
            <ToggleButton value="unplanned" color="error">
              Unplanned ({unplannedCount})
            </ToggleButton>
            <ToggleButton value="planned" color="primary">
              Planned ({plannedCount})
            </ToggleButton>
          </ToggleButtonGroup>

          <TextField
            size="small"
            label="Filter site / cell / ID"
            value={siteQuery}
            onChange={(e) => setSiteQuery(e.target.value)}
            sx={{ minWidth: 210 }}
          />

          <Select
            size="small"
            value={vendorFilter}
            onChange={(e) => setVendorFilter(e.target.value)}
            sx={{ minWidth: 130 }}
          >
            {vendors.map((v) => (
              <MenuItem key={v} value={v}>
                {v === 'ALL' ? 'All Vendors' : v}
              </MenuItem>
            ))}
          </Select>

          <ToggleButtonGroup
            size="small"
            exclusive
            value={useIst ? 'ist' : 'utc'}
            onChange={(_, v) => v && onToggleIst(v === 'ist')}
          >
            <ToggleButton value="utc">UTC</ToggleButton>
            <ToggleButton value="ist">IST (+05:30)</ToggleButton>
          </ToggleButtonGroup>
        </Stack>
      </Paper>

      <Grid container spacing={2}>
        {/* MUI X BarChart of Incident Durations */}
        <Grid size={{ xs: 12, lg: 5 }}>
          <Paper sx={{ p: 2, height: '100%' }}>
            <Typography variant="subtitle2" fontWeight={700} gutterBottom>
              Incident Durations (Minutes)
            </Typography>
            {topChartData.length > 0 ? (
              <BarChart
                height={320}
                xAxis={[
                  {
                    scaleType: 'band',
                    data: topChartData.map((i) => `${i.site_id} (${i.id})`),
                    tickLabelStyle: { fontSize: 10 },
                  },
                ]}
                series={[
                  {
                    label: 'Unplanned (min)',
                    data: topChartData.map((i) => (i.planned ? 0 : i.duration_mins)),
                    color: '#ef4444',
                  },
                  {
                    label: 'Planned (min)',
                    data: topChartData.map((i) => (i.planned ? i.duration_mins : 0)),
                    color: '#38bdf8',
                  },
                ]}
                grid={{ horizontal: true }}
                margin={{ left: 48, right: 16, top: 32, bottom: 50 }}
              />
            ) : (
              <Box sx={{ height: 320, display: 'flex', alignItems: 'center', justifyContent: 'center' }}>
                <Typography color="text.secondary">No incidents match the current filters.</Typography>
              </Box>
            )}
          </Paper>
        </Grid>

        {/* Incidents Table */}
        <Grid size={{ xs: 12, lg: 7 }}>
          <Paper sx={{ p: 0, overflow: 'hidden' }}>
            <TableContainer sx={{ maxHeight: 440 }}>
              <Table size="small" stickyHeader>
                <TableHead>
                  <TableRow>
                    <TableCell>ID</TableCell>
                    <TableCell>Site</TableCell>
                    <TableCell>Vendor</TableCell>
                    <TableCell>Cells</TableCell>
                    <TableCell>Start ({useIst ? 'IST' : 'UTC'})</TableCell>
                    <TableCell>Duration</TableCell>
                    <TableCell>Classification</TableCell>
                    <TableCell align="right">Actions</TableCell>
                  </TableRow>
                </TableHead>
                <TableBody>
                  {filtered.length === 0 ? (
                    <TableRow>
                      <TableCell colSpan={8} align="center" sx={{ py: 4 }}>
                        <Typography color="text.secondary">
                          No incidents match your filter criteria.
                        </Typography>
                      </TableCell>
                    </TableRow>
                  ) : (
                    filtered.map((inc) => (
                      <TableRow
                        key={inc.id}
                        hover
                        tabIndex={0}
                        onClick={() => setSelectedIncident(inc)}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter' || e.key === ' ') {
                            e.preventDefault();
                            setSelectedIncident(inc);
                          }
                        }}
                        sx={{ cursor: 'pointer' }}
                      >
                        <TableCell>
                          <Typography variant="caption" fontFamily="monospace" fontWeight={700}>
                            {inc.id}
                          </Typography>
                        </TableCell>
                        <TableCell>
                          <Typography variant="body2" fontWeight={600}>
                            {inc.site_id}
                          </Typography>
                        </TableCell>
                        <TableCell>{inc.vendor}</TableCell>
                        <TableCell>
                          <Typography variant="caption" fontFamily="monospace">
                            {inc.affected_cells.join(', ')}
                          </Typography>
                        </TableCell>
                        <TableCell>
                          <Typography variant="caption" fontFamily="monospace">
                            {formatTimestamp(inc.start_utc, useIst)}
                          </Typography>
                        </TableCell>
                        <TableCell>{inc.duration_mins} min</TableCell>
                        <TableCell>
                          {inc.planned ? (
                            <Chip
                              size="small"
                              color="primary"
                              icon={<EventAvailableIcon />}
                              label={inc.ticket ?? 'Planned'}
                            />
                          ) : (
                            <Chip
                              size="small"
                              color="error"
                              icon={<WarningAmberIcon />}
                              label="Unplanned"
                            />
                          )}
                        </TableCell>
                        <TableCell align="right">
                          <Button
                            size="small"
                            startIcon={<MapIcon />}
                            onClick={(e) => {
                              e.stopPropagation();
                              onInspectMap(
                                inc.site_id,
                                Math.max(0, inc.start_slot - 12),
                                Math.min(Math.max(1, totalSlots), inc.end_slot + 12)
                              );
                            }}
                          >
                            Map
                          </Button>
                        </TableCell>
                      </TableRow>
                    ))
                  )}
                </TableBody>
              </Table>
            </TableContainer>
          </Paper>
        </Grid>
      </Grid>

      {/* Details Drawer */}
      <Drawer
        anchor="right"
        open={Boolean(selectedIncident)}
        onClose={() => setSelectedIncident(null)}
        PaperProps={{ sx: { width: { xs: '100%', sm: 440 }, p: 2.5, bgcolor: '#0f172a' } }}
      >
        {selectedIncident && (
          <Stack spacing={2}>
            <Stack direction="row" justifyContent="space-between" alignItems="center">
              <Stack direction="row" spacing={1} alignItems="center">
                <Typography variant="h6" fontWeight={700}>
                  {selectedIncident.id} — {selectedIncident.site_id}
                </Typography>
                <Chip
                  size="small"
                  color={selectedIncident.planned ? 'primary' : 'error'}
                  label={selectedIncident.planned ? 'Planned' : 'Unplanned'}
                />
              </Stack>
              <Button size="small" onClick={() => setSelectedIncident(null)}>
                <CloseIcon />
              </Button>
            </Stack>

            <Divider />

            <Stack spacing={0.75}>
              <Typography variant="body2">
                <strong>Vendor / Cluster:</strong> {selectedIncident.vendor} ·{' '}
                {selectedIncident.cluster}
              </Typography>
              <Typography variant="body2">
                <strong>Span:</strong> {formatTimestamp(selectedIncident.start_utc, useIst)} →{' '}
                {formatTimestamp(selectedIncident.end_utc, useIst)} ({selectedIncident.duration_mins}{' '}
                mins)
              </Typography>
              <Typography variant="body2">
                <strong>Affected Cells:</strong> {selectedIncident.affected_cells.join(', ')}
              </Typography>
              {selectedIncident.ticket && (
                <Paper sx={{ p: 1.5, bgcolor: 'rgba(56, 189, 248, 0.08)' }}>
                  <Typography variant="caption" color="primary" fontWeight={700} display="block">
                    Matched Maintenance Window
                  </Typography>
                  <Typography variant="body2">
                    Ticket: <strong>{selectedIncident.ticket}</strong>
                  </Typography>
                  <Typography variant="caption" color="text.secondary">
                    {selectedIncident.activity}
                  </Typography>
                </Paper>
              )}
            </Stack>

            <Typography variant="subtitle2" fontWeight={700}>
              Per-Cell Down Runs (R4 + R5)
            </Typography>
            <TableContainer component={Paper}>
              <Table size="small">
                <TableHead>
                  <TableRow>
                    <TableCell>Cell</TableCell>
                    <TableCell>Intervals</TableCell>
                    <TableCell>Start ({useIst ? 'IST' : 'UTC'})</TableCell>
                  </TableRow>
                </TableHead>
                <TableBody>
                  {selectedIncident.cell_runs.map((run, idx) => (
                    <TableRow key={`${run.cell_id}-${idx}`}>
                      <TableCell>{run.cell_id}</TableCell>
                      <TableCell>{run.intervals}</TableCell>
                      <TableCell>
                        <Typography variant="caption" fontFamily="monospace">
                          {formatTimestamp(run.start_utc, useIst)}
                        </Typography>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </TableContainer>

            <Button
              variant="contained"
              startIcon={<MapIcon />}
              onClick={() => {
                const inc = selectedIncident;
                setSelectedIncident(null);
                onInspectMap(
                  inc.site_id,
                  Math.max(0, inc.start_slot - 12),
                  Math.min(Math.max(1, totalSlots), inc.end_slot + 12)
                );
              }}
            >
              Inspect Site & Span on Cell Map
            </Button>
          </Stack>
        )}
      </Drawer>
    </Stack>
  );
};
