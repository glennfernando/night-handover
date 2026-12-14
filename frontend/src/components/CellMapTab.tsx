import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  Box,
  Button,
  Chip,
  FormControlLabel,
  IconButton,
  Paper,
  Slider,
  Stack,
  Switch,
  TextField,
  ToggleButton,
  ToggleButtonGroup,
  Tooltip,
  Typography,
} from '@mui/material';
import { LineChart } from '@mui/x-charts';
import RestartAltIcon from '@mui/icons-material/RestartAlt';
import CloseIcon from '@mui/icons-material/Close';
import WarningAmberIcon from '@mui/icons-material/WarningAmber';
import NightsStayIcon from '@mui/icons-material/NightsStay';
import BuildIcon from '@mui/icons-material/Build';
import type { HeatmapResponse, Incident, SleepingSuspect } from '../types';
import { formatTimestamp } from '../api';

interface CellMapTabProps {
  heatmap: HeatmapResponse | null;
  metric: 'status' | 'volume' | 'prb';
  onMetricChange: (m: 'status' | 'volume' | 'prb') => void;
  useIst: boolean;
  onToggleIst: (ist: boolean) => void;
  initialFocus: { siteFilter: string; range: [number, number] } | null;
  incidents: Incident[];
  sleepingSuspects: SleepingSuspect[];
}

interface HoverInfo {
  rowIdx: number;
  origRow: number;
  cellId: string;
  siteId: string;
  vendor: string;
  cluster: string;
  bandMhz: number;
  slot: number;
  tsEpoch: number;
  val: number;
  maintTicket: string | null;
  x: number;
  y: number;
}

type RowDensity = 'fit' | 'comfortable' | 'expanded';
type QuickScope = 'all' | 'incidents' | 'sleeping' | 'maintenance';

const LABEL_GUTTER_W = 196;
const VIEWPORT_H = 540;
const TIME_AXIS_H = 28;

export const CellMapTab: React.FC<CellMapTabProps> = ({
  heatmap,
  metric,
  onMetricChange,
  useIst,
  onToggleIst,
  initialFocus,
  incidents,
  sleepingSuspects,
}) => {
  const totalSlots = heatmap?.total_slots ?? 0;
  const [range, setRange] = useState<[number, number]>([0, 1]);
  const [siteFilter, setSiteFilter] = useState('');
  const [quickScope, setQuickScope] = useState<QuickScope>('all');
  const [density, setDensity] = useState<RowDensity>('comfortable');
  const [colorBlindSafe, setColorBlindSafe] = useState(false);
  const [hoverInfo, setHoverInfo] = useState<HoverInfo | null>(null);
  const [pinnedCellId, setPinnedCellId] = useState<string | null>(null);
  const [scrollTop, setScrollTop] = useState(0);

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const axisCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const dragStartSlot = useRef<number | null>(null);

  useEffect(() => {
    if (totalSlots > 0 && !initialFocus) {
      setRange([0, totalSlots]);
    }
  }, [totalSlots, initialFocus]);

  useEffect(() => {
    if (initialFocus) {
      setSiteFilter(initialFocus.siteFilter);
      const maxS = totalSlots > 0 ? totalSlots : initialFocus.range[1];
      setRange([
        Math.max(0, initialFocus.range[0]),
        Math.min(maxS, initialFocus.range[1]),
      ]);
      setQuickScope('all');
    }
  }, [initialFocus, totalSlots]);

  const incidentCellSet = useMemo(() => {
    const set = new Set<string>();
    for (const inc of incidents) {
      for (const cid of inc.affected_cells) set.add(cid);
    }
    return set;
  }, [incidents]);

  const sleepingCellSet = useMemo(
    () => new Set(sleepingSuspects.filter((s) => s.is_sleeping).map((s) => s.cell_id)),
    [sleepingSuspects]
  );

  const maintBySite = useMemo(() => {
    const map = new Map<string, { start: number; end: number; ticket: string }[]>();
    if (!heatmap) return map;
    for (const band of heatmap.maintenance_bands) {
      const list = map.get(band.site_id) ?? [];
      list.push({ start: band.start_slot, end: band.end_slot, ticket: band.ticket });
      map.set(band.site_id, list);
    }
    return map;
  }, [heatmap]);

  // Filtered row indices
  const filteredRows = useMemo(() => {
    if (!heatmap) return [];
    const q = siteFilter.trim().toLowerCase();
    const indices: number[] = [];
    heatmap.cells.forEach((c, idx) => {
      if (quickScope === 'incidents' && !incidentCellSet.has(c.cell_id)) return;
      if (quickScope === 'sleeping' && !sleepingCellSet.has(c.cell_id)) return;
      if (quickScope === 'maintenance' && !maintBySite.has(c.site_id)) return;

      if (
        !q ||
        c.cell_id.toLowerCase().includes(q) ||
        c.site_id.toLowerCase().includes(q) ||
        c.vendor.toLowerCase().includes(q) ||
        c.cluster.toLowerCase().includes(q)
      ) {
        indices.push(idx);
      }
    });
    return indices;
  }, [heatmap, siteFilter, quickScope, incidentCellSet, sleepingCellSet, maintBySite]);

  const rowHeight = useMemo(() => {
    if (density === 'expanded') return 24;
    if (density === 'comfortable') return 16;
    return Math.max(1.1, VIEWPORT_H / Math.max(1, filteredRows.length));
  }, [density, filteredRows.length]);

  const totalVirtualHeight =
    density === 'fit' ? VIEWPORT_H : Math.max(VIEWPORT_H, filteredRows.length * rowHeight);

  // Reset scroll when filter changes
  useEffect(() => {
    setScrollTop(0);
    if (scrollRef.current) scrollRef.current.scrollTop = 0;
  }, [siteFilter, quickScope, density]);

  // Draw top time axis
  useEffect(() => {
    const canvas = axisCanvasRef.current;
    if (!canvas || !heatmap) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const w = canvas.width;
    const h = canvas.height;
    ctx.clearRect(0, 0, w, h);
    ctx.fillStyle = '#0f172a';
    ctx.fillRect(0, 0, w, h);

    const [startSlot, endSlot] = range;
    const visibleCols = Math.max(1, endSlot - startSlot);
    const stepSlots = visibleCols > 288 ? 72 : visibleCols > 96 ? 24 : 6; // 6h, 2h, 30m

    ctx.font = '11px monospace';
    ctx.textBaseline = 'middle';

    for (let s = Math.ceil(startSlot / stepSlots) * stepSlots; s <= endSlot; s += stepSlots) {
      const x = ((s - startSlot) / visibleCols) * w;
      ctx.strokeStyle = 'rgba(148, 163, 184, 0.35)';
      ctx.beginPath();
      ctx.moveTo(x, h - 8);
      ctx.lineTo(x, h);
      ctx.stroke();

      const epoch = heatmap.start_epoch + s * heatmap.interval_secs;
      const offsetMs = useIst ? 5.5 * 3600 * 1000 : 0;
      const d = new Date(epoch * 1000 + offsetMs);
      const pad = (n: number) => String(n).padStart(2, '0');
      const label = `${pad(d.getUTCDate())}/${pad(d.getUTCMonth() + 1)} ${pad(
        d.getUTCHours()
      )}:${pad(d.getUTCMinutes())}`;

      ctx.fillStyle = '#94a3b8';
      const tx = Math.min(w - 78, Math.max(4, x + 4));
      ctx.fillText(label, tx, h / 2 - 2);
    }

    // Hover crosshair tick
    if (hoverInfo) {
      const hx = ((hoverInfo.slot + 0.5 - startSlot) / visibleCols) * w;
      ctx.fillStyle = '#38bdf8';
      ctx.fillRect(hx - 1, 0, 2, h);
    }
  }, [heatmap, range, useIst, hoverInfo]);

  // Virtualized high-speed canvas rendering (>= 30fps scrubbing, crisp cell borders & site grouping)
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !heatmap) return;

    const rafId = requestAnimationFrame(() => {
      const ctx = canvas.getContext('2d');
      if (!ctx) return;

      const width = canvas.width;
      const height = canvas.height;
      ctx.clearRect(0, 0, width, height);
      ctx.fillStyle = '#0b1120';
      ctx.fillRect(0, 0, width, height);

      const [startSlot, endSlot] = range;
      const visibleCols = Math.max(1, endSlot - startSlot);
      const totalCols = heatmap.to_slot - heatmap.from_slot;
      const cellW = width / visibleCols;

      const upColor = colorBlindSafe ? '#0072B2' : '#16a34a';
      const downColor = colorBlindSafe ? '#D55E00' : '#dc2626';
      const missingColor = '#475569';

      const firstVisibleIdx =
        density === 'fit' ? 0 : Math.max(0, Math.floor(scrollTop / rowHeight));
      const lastVisibleIdx =
        density === 'fit'
          ? filteredRows.length - 1
          : Math.min(filteredRows.length - 1, Math.ceil((scrollTop + height) / rowHeight));

      for (let rIdx = firstVisibleIdx; rIdx <= lastVisibleIdx; rIdx++) {
        const origRow = filteredRows[rIdx];
        const cellMeta = heatmap.cells[origRow];
        const rowOffset = origRow * totalCols;
        const y = density === 'fit' ? rIdx * rowHeight : rIdx * rowHeight - scrollTop;
        const gap = rowHeight >= 10 ? 2 : rowHeight >= 4 ? 1 : 0;
        const barH = Math.max(1, rowHeight - gap);

        // Subtle site-band background tint for odd sites so 3-cell towers stand out
        const prevSite = rIdx > 0 ? heatmap.cells[filteredRows[rIdx - 1]].site_id : null;
        const isSiteBoundary = prevSite !== null && prevSite !== cellMeta.site_id;

        for (let c = 0; c < visibleCols; c++) {
          const slot = startSlot + c;
          const val = heatmap.values[rowOffset + (slot - heatmap.from_slot)];
          const x = c * cellW;
          const w = cellW > 4 ? cellW - 0.5 : Math.max(1, Math.ceil(cellW));

          if (metric === 'status') {
            ctx.fillStyle = val === 2 ? downColor : val === 1 ? upColor : missingColor;
          } else if (metric === 'volume') {
            if (val < 0) {
              ctx.fillStyle = missingColor;
            } else {
              const norm = Math.min(1, val / 16.0);
              const l = Math.round(18 + norm * 52);
              ctx.fillStyle = `hsl(198, 85%, ${l}%)`;
            }
          } else {
            if (val < 0) {
              ctx.fillStyle = missingColor;
            } else {
              const norm = Math.min(1, val / 100);
              const hue = Math.round(140 - norm * 140);
              ctx.fillStyle = `hsl(${hue}, 78%, 45%)`;
            }
          }
          ctx.fillRect(x, y, w, barH);
        }

        // Maintenance overlay band
        const bands = maintBySite.get(cellMeta.site_id);
        if (bands) {
          ctx.fillStyle = 'rgba(250, 204, 21, 0.32)';
          for (const b of bands) {
            const bs = Math.max(startSlot, b.start);
            const be = Math.min(endSlot, b.end);
            if (be > bs) {
              ctx.fillRect((bs - startSlot) * cellW, y, Math.max(2, (be - bs) * cellW), barH);
            }
          }
        }

        // Crisp site separator line between distinct towers
        if (isSiteBoundary && rowHeight >= 6) {
          ctx.fillStyle = 'rgba(148, 163, 184, 0.45)';
          ctx.fillRect(0, y - 1, width, 1.5);
        }

        // Highlight pinned or hovered row
        if (pinnedCellId === cellMeta.cell_id) {
          ctx.strokeStyle = '#facc15';
          ctx.lineWidth = 2;
          ctx.strokeRect(1, y, width - 2, barH);
        } else if (hoverInfo && hoverInfo.origRow === origRow) {
          ctx.strokeStyle = '#38bdf8';
          ctx.lineWidth = 1.5;
          ctx.strokeRect(0, y, width, barH);
        }
      }

      // Vertical hover guide line
      if (hoverInfo) {
        const hx = ((hoverInfo.slot + 0.5 - startSlot) / visibleCols) * width;
        ctx.fillStyle = 'rgba(56, 189, 248, 0.55)';
        ctx.fillRect(hx, 0, 1.5, height);
      }
    });

    return () => cancelAnimationFrame(rafId);
  }, [
    heatmap,
    range,
    filteredRows,
    metric,
    colorBlindSafe,
    maintBySite,
    density,
    rowHeight,
    scrollTop,
    hoverInfo,
    pinnedCellId,
  ]);

  // Visible row labels synced with scrollTop for the left Y-axis gutter
  const visibleLabelRows = useMemo(() => {
    if (!heatmap || density === 'fit') return [];
    const first = Math.max(0, Math.floor(scrollTop / rowHeight));
    const last = Math.min(
      filteredRows.length - 1,
      Math.ceil((scrollTop + VIEWPORT_H) / rowHeight)
    );
    const items: {
      rIdx: number;
      origRow: number;
      top: number;
      isSiteStart: boolean;
      cell: HeatmapResponse['cells'][number];
    }[] = [];
    for (let rIdx = first; rIdx <= last; rIdx++) {
      const origRow = filteredRows[rIdx];
      const cell = heatmap.cells[origRow];
      const prevSite = rIdx > 0 ? heatmap.cells[filteredRows[rIdx - 1]].site_id : null;
      items.push({
        rIdx,
        origRow,
        top: rIdx * rowHeight - scrollTop,
        isSiteStart: prevSite !== null && prevSite !== cell.site_id,
        cell,
      });
    }
    return items;
  }, [heatmap, density, scrollTop, rowHeight, filteredRows]);

  const computeCellAtPointer = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    if (!canvas || !heatmap || filteredRows.length === 0) return null;
    const rect = canvas.getBoundingClientRect();
    const relX = Math.min(0.9999, Math.max(0, (e.clientX - rect.left) / rect.width));
    const relY = Math.min(rect.height - 1, Math.max(0, e.clientY - rect.top));

    const [startSlot, endSlot] = range;
    const visibleCols = Math.max(1, endSlot - startSlot);
    const colIdx = Math.min(visibleCols - 1, Math.max(0, Math.floor(relX * visibleCols)));

    const rIdx =
      density === 'fit'
        ? Math.min(filteredRows.length - 1, Math.floor((relY / rect.height) * filteredRows.length))
        : Math.min(filteredRows.length - 1, Math.floor((relY + scrollTop) / rowHeight));

    const origRow = filteredRows[rIdx];
    const cellMeta = heatmap.cells[origRow];
    const slot = startSlot + colIdx;
    const totalCols = heatmap.to_slot - heatmap.from_slot;
    const val = heatmap.values[origRow * totalCols + (slot - heatmap.from_slot)];

    const bands = maintBySite.get(cellMeta.site_id);
    const matchedBand = bands?.find((b) => slot >= b.start && slot < b.end) ?? null;

    return {
      rowIdx: rIdx,
      origRow,
      cellId: cellMeta.cell_id,
      siteId: cellMeta.site_id,
      vendor: cellMeta.vendor,
      cluster: cellMeta.cluster,
      bandMhz: cellMeta.band_mhz,
      slot,
      tsEpoch: heatmap.start_epoch + slot * heatmap.interval_secs,
      val,
      maintTicket: matchedBand?.ticket ?? null,
      x: e.clientX - rect.left,
      y: e.clientY - rect.top,
    };
  };

  const handleMouseMove = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const info = computeCellAtPointer(e);
    if (info) setHoverInfo(info);
  };

  const handleMouseDown = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    const relX = (e.clientX - rect.left) / rect.width;
    const [startSlot, endSlot] = range;
    dragStartSlot.current = Math.round(startSlot + relX * (endSlot - startSlot));
  };

  const handleMouseUp = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    if (!canvas || dragStartSlot.current === null) return;
    const rect = canvas.getBoundingClientRect();
    const relX = (e.clientX - rect.left) / rect.width;
    const [startSlot, endSlot] = range;
    const endBrush = Math.round(startSlot + relX * (endSlot - startSlot));
    const a = Math.max(0, Math.min(dragStartSlot.current, endBrush));
    const b = Math.min(Math.max(1, totalSlots), Math.max(dragStartSlot.current, endBrush));
    const draggedSlots = Math.abs(endBrush - dragStartSlot.current);
    dragStartSlot.current = null;

    if (draggedSlots >= 4 && b - a >= 6) {
      setRange([a, b]);
    } else {
      // Single click: pin cell for detailed tower comparison below
      const info = computeCellAtPointer(e);
      if (info) setPinnedCellId(info.cellId);
    }
  };

  // Build pinned cell + site siblings series for MUI X LineChart
  const pinnedData = useMemo(() => {
    if (!heatmap || !pinnedCellId) return null;
    const target = heatmap.cells.find((c) => c.cell_id === pinnedCellId);
    if (!target) return null;
    const siteCells = heatmap.cells
      .map((c, idx) => ({ cell: c, idx }))
      .filter(({ cell }) => cell.site_id === target.site_id);

    const totalCols = heatmap.to_slot - heatmap.from_slot;
    const [startSlot, endSlot] = range;
    // Downsample to <= 96 points for clean MUI X LineChart rendering
    const span = endSlot - startSlot;
    const binSize = Math.max(1, Math.ceil(span / 96));
    const xLabels: string[] = [];
    const seriesByCell: Record<string, (number | null)[]> = {};
    for (const sc of siteCells) seriesByCell[sc.cell.cell_id] = [];

    for (let s = startSlot; s < endSlot; s += binSize) {
      const epoch = heatmap.start_epoch + s * heatmap.interval_secs;
      xLabels.push(formatTimestamp(epoch, useIst).slice(5, 16));
      for (const sc of siteCells) {
        let sum = 0;
        let cnt = 0;
        for (let k = 0; k < binSize && s + k < endSlot; k++) {
          const v = heatmap.values[sc.idx * totalCols + (s + k - heatmap.from_slot)];
          if (v >= 0) {
            sum += v;
            cnt++;
          }
        }
        seriesByCell[sc.cell.cell_id].push(cnt > 0 ? Number((sum / cnt).toFixed(2)) : null);
      }
    }

    return { target, siteCells, xLabels, seriesByCell };
  }, [heatmap, pinnedCellId, range, useIst]);

  const stepSecs = heatmap?.interval_secs ?? 300;
  const startEpoch = heatmap ? heatmap.start_epoch + range[0] * stepSecs : 0;
  const endEpoch = heatmap ? heatmap.start_epoch + range[1] * stepSecs : 0;

  return (
    <Stack spacing={2}>
      <Paper sx={{ p: 2 }}>
        <Stack direction="row" spacing={1.5} alignItems="center" flexWrap="wrap" useFlexGap>
          <ToggleButtonGroup
            size="small"
            exclusive
            value={metric}
            onChange={(_, v) => v && onMetricChange(v)}
          >
            <ToggleButton value="status">Status (Up / Down / Missing)</ToggleButton>
            <ToggleButton value="volume">Traffic Volume (MB)</ToggleButton>
            <ToggleButton value="prb">PRB Utilization (%)</ToggleButton>
          </ToggleButtonGroup>

          <ToggleButtonGroup
            size="small"
            exclusive
            value={density}
            onChange={(_, v) => v && setDensity(v)}
          >
            <ToggleButton value="comfortable">Labeled (16px/cell)</ToggleButton>
            <ToggleButton value="expanded">Expanded (24px/cell)</ToggleButton>
            <ToggleButton value="fit">Fit All ({heatmap?.cells.length ?? 0})</ToggleButton>
          </ToggleButtonGroup>

          <TextField
            size="small"
            label="Filter site / cell / vendor / cluster"
            value={siteFilter}
            onChange={(e) => setSiteFilter(e.target.value)}
            sx={{ minWidth: 230 }}
          />

          <ToggleButtonGroup
            size="small"
            exclusive
            value={useIst ? 'ist' : 'utc'}
            onChange={(_, v) => v && onToggleIst(v === 'ist')}
          >
            <ToggleButton value="utc">UTC</ToggleButton>
            <ToggleButton value="ist">IST (+05:30)</ToggleButton>
          </ToggleButtonGroup>

          <FormControlLabel
            control={
              <Switch
                size="small"
                checked={colorBlindSafe}
                onChange={(e) => setColorBlindSafe(e.target.checked)}
              />
            }
            label={<Typography variant="caption">Color-blind-safe</Typography>}
          />

          <Button
            size="small"
            startIcon={<RestartAltIcon />}
            onClick={() => {
              setRange([0, Math.max(1, totalSlots)]);
              setSiteFilter('');
              setQuickScope('all');
            }}
          >
            Reset
          </Button>
        </Stack>

        {/* Quick focus scopes */}
        <Stack direction="row" spacing={1} alignItems="center" flexWrap="wrap" useFlexGap sx={{ mt: 1.5 }}>
          <Typography variant="caption" color="text.secondary" sx={{ mr: 0.5 }}>
            Quick Scope:
          </Typography>
          <Chip
            size="small"
            clickable
            label={`All Cells (${heatmap?.cells.length ?? 0})`}
            color={quickScope === 'all' ? 'primary' : 'default'}
            variant={quickScope === 'all' ? 'filled' : 'outlined'}
            onClick={() => setQuickScope('all')}
          />
          <Chip
            size="small"
            clickable
            icon={<WarningAmberIcon />}
            label={`Incident Cells (${incidentCellSet.size})`}
            color={quickScope === 'incidents' ? 'error' : 'default'}
            variant={quickScope === 'incidents' ? 'filled' : 'outlined'}
            onClick={() => setQuickScope('incidents')}
          />
          <Chip
            size="small"
            clickable
            icon={<NightsStayIcon />}
            label={`Sleeping Suspects (${sleepingCellSet.size})`}
            color={quickScope === 'sleeping' ? 'warning' : 'default'}
            variant={quickScope === 'sleeping' ? 'filled' : 'outlined'}
            onClick={() => setQuickScope('sleeping')}
          />
          <Chip
            size="small"
            clickable
            icon={<BuildIcon />}
            label={`Maintenance Sites (${maintBySite.size} sites)`}
            color={quickScope === 'maintenance' ? 'info' : 'default'}
            variant={quickScope === 'maintenance' ? 'filled' : 'outlined'}
            onClick={() => setQuickScope('maintenance')}
          />
        </Stack>

        {/* Time scrubber */}
        <Box sx={{ mt: 1.5, px: 1 }}>
          <Stack direction="row" justifyContent="space-between" mb={0.5} flexWrap="wrap">
            <Typography variant="caption" color="text.secondary">
              Window: <strong>{formatTimestamp(startEpoch, useIst)}</strong> →{' '}
              <strong>{formatTimestamp(endEpoch, useIst)}</strong> ({range[1] - range[0]} intervals ·{' '}
              <strong>{filteredRows.length}</strong> cells shown)
            </Typography>
            <Typography variant="caption" color="text.secondary">
              Click any cell row to inspect its 3-cell tower timeline · Drag horizontally to zoom
            </Typography>
          </Stack>
          <Slider
            size="small"
            value={range}
            min={0}
            max={Math.max(1, totalSlots)}
            step={1}
            disabled={totalSlots <= 1}
            disableSwap
            onChange={(_, v) => setRange(v as [number, number])}
            valueLabelDisplay="auto"
            valueLabelFormat={(slot) =>
              heatmap ? formatTimestamp(heatmap.start_epoch + slot * stepSecs, useIst) : String(slot)
            }
          />
        </Box>

        {/* Legend */}
        <Stack direction="row" spacing={1.5} alignItems="center" flexWrap="wrap" sx={{ mt: 0.5 }}>
          {metric === 'status' ? (
            <>
              <Chip
                size="small"
                label="Up (avail_sec > 0)"
                sx={{ bgcolor: colorBlindSafe ? '#0072B2' : '#16a34a', color: '#fff' }}
              />
              <Chip
                size="small"
                label="Down (avail_sec = 0)"
                sx={{ bgcolor: colorBlindSafe ? '#D55E00' : '#dc2626', color: '#fff' }}
              />
              <Chip size="small" label="Missing Row" sx={{ bgcolor: '#475569', color: '#fff' }} />
            </>
          ) : (
            <Chip size="small" label="Grey = Missing Row" sx={{ bgcolor: '#475569', color: '#fff' }} />
          )}
          <Chip
            size="small"
            label="Yellow Band = Planned Maintenance"
            sx={{ bgcolor: 'rgba(250, 204, 21, 0.35)', color: '#fef08a' }}
          />
        </Stack>
      </Paper>

      {/* Split Y-Axis Cell Labels + Synchronized Time Axis + Virtualized Canvas Heatmap */}
      <Paper sx={{ p: 1.5, position: 'relative', overflow: 'hidden' }}>
        {!heatmap ? (
          <Box sx={{ height: VIEWPORT_H, display: 'flex', alignItems: 'center', justifyContent: 'center' }}>
            <Typography color="text.secondary">Loading cell matrix...</Typography>
          </Box>
        ) : filteredRows.length === 0 ? (
          <Box sx={{ height: 240, display: 'flex', alignItems: 'center', justifyContent: 'center' }}>
            <Typography color="text.secondary">
              No cells match the active filter / scope.
            </Typography>
          </Box>
        ) : (
          <Box sx={{ display: 'flex', flexDirection: 'column' }}>
            {/* Top Axis Row */}
            <Box sx={{ display: 'flex', borderBottom: '1px solid rgba(148,163,184,0.2)' }}>
              <Box
                sx={{
                  width: density === 'fit' ? 0 : LABEL_GUTTER_W,
                  flexShrink: 0,
                  height: TIME_AXIS_H,
                  display: density === 'fit' ? 'none' : 'flex',
                  alignItems: 'center',
                  px: 1,
                  bgcolor: '#0f172a',
                  borderRight: '1px solid rgba(148,163,184,0.2)',
                }}
              >
                <Typography variant="caption" fontWeight={700} color="text.secondary">
                  CELL ID · VENDOR · BAND
                </Typography>
              </Box>
              <Box sx={{ flexGrow: 1, height: TIME_AXIS_H }}>
                <canvas
                  ref={axisCanvasRef}
                  width={1000}
                  height={TIME_AXIS_H}
                  style={{ width: '100%', height: TIME_AXIS_H, display: 'block' }}
                />
              </Box>
            </Box>

            {/* Body: Left Labels + Canvas + Virtual Scrollbar */}
            <Box sx={{ display: 'flex', position: 'relative', height: VIEWPORT_H }}>
              {/* Sticky Y-Axis Cell Labels */}
              {density !== 'fit' && (
                <Box
                  sx={{
                    width: LABEL_GUTTER_W,
                    flexShrink: 0,
                    height: VIEWPORT_H,
                    overflow: 'hidden',
                    position: 'relative',
                    bgcolor: '#0f172a',
                    borderRight: '1px solid rgba(148,163,184,0.2)',
                  }}
                >
                  {visibleLabelRows.map(({ rIdx, top, isSiteStart, cell }) => {
                    const isHovered = hoverInfo?.rowIdx === rIdx;
                    const isPinned = pinnedCellId === cell.cell_id;
                    const hasIncident = incidentCellSet.has(cell.cell_id);
                    const isSleeping = sleepingCellSet.has(cell.cell_id);

                    return (
                      <Box
                        key={cell.cell_id}
                        onClick={() => setPinnedCellId(cell.cell_id)}
                        sx={{
                          position: 'absolute',
                          top,
                          left: 0,
                          right: 0,
                          height: rowHeight,
                          px: 1,
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          cursor: 'pointer',
                          borderTop: isSiteStart
                            ? '1.5px solid rgba(148, 163, 184, 0.45)'
                            : '1px solid rgba(148, 163, 184, 0.08)',
                          bgcolor: isPinned
                            ? 'rgba(250, 204, 21, 0.16)'
                            : isHovered
                            ? 'rgba(56, 189, 248, 0.18)'
                            : 'transparent',
                          '&:hover': { bgcolor: 'rgba(56, 189, 248, 0.18)' },
                        }}
                      >
                        <Stack direction="row" spacing={0.75} alignItems="center" sx={{ minWidth: 0 }}>
                          <Box
                            sx={{
                              width: 7,
                              height: 7,
                              borderRadius: '50%',
                              flexShrink: 0,
                              bgcolor: isSleeping
                                ? '#f59e0b'
                                : hasIncident
                                ? '#ef4444'
                                : '#22c55e',
                            }}
                          />
                          <Typography
                            variant="caption"
                            fontFamily="monospace"
                            fontWeight={isPinned || isHovered ? 700 : 500}
                            noWrap
                            sx={{
                              fontSize: rowHeight >= 20 ? 11.5 : 10.5,
                              color: isPinned ? '#fde047' : '#e2e8f0',
                            }}
                          >
                            {cell.cell_id}
                          </Typography>
                        </Stack>
                        <Typography
                          variant="caption"
                          color="text.secondary"
                          noWrap
                          sx={{ fontSize: 10 }}
                        >
                          {cell.vendor.slice(0, 1)}·{cell.band_mhz}
                        </Typography>
                      </Box>
                    );
                  })}
                </Box>
              )}

              {/* Canvas viewport + synchronized vertical scrollbar */}
              <Box
                sx={{
                  flexGrow: 1,
                  position: 'relative',
                  height: VIEWPORT_H,
                  overflow: 'hidden',
                }}
              >
                <canvas
                  ref={canvasRef}
                  width={1000}
                  height={VIEWPORT_H}
                  onMouseMove={handleMouseMove}
                  onMouseLeave={() => setHoverInfo(null)}
                  onMouseDown={handleMouseDown}
                  onMouseUp={handleMouseUp}
                  onWheel={(e) => {
                    if (density !== 'fit' && scrollRef.current) {
                      scrollRef.current.scrollTop += e.deltaY;
                    }
                  }}
                  style={{
                    width: 'calc(100% - 14px)',
                    height: VIEWPORT_H,
                    display: 'block',
                    cursor: 'crosshair',
                  }}
                />

                {/* Dedicated slim vertical scroll rail for virtual scrolling */}
                {density !== 'fit' && (
                  <Box
                    ref={scrollRef}
                    onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
                    sx={{
                      position: 'absolute',
                      top: 0,
                      right: 0,
                      bottom: 0,
                      width: 14,
                      overflowY: 'scroll',
                      overflowX: 'hidden',
                      bgcolor: '#0f172a',
                    }}
                  >
                    <Box sx={{ height: totalVirtualHeight, width: 1 }} />
                  </Box>
                )}

                {/* Hover Inspector Card */}
                {hoverInfo && (
                  <Paper
                    elevation={6}
                    sx={{
                      position: 'absolute',
                      left: Math.min(hoverInfo.x + 14, 680),
                      top: Math.max(8, Math.min(hoverInfo.y - 40, VIEWPORT_H - 130)),
                      p: 1.25,
                      pointerEvents: 'none',
                      bgcolor: 'rgba(15, 23, 42, 0.96)',
                      border: '1px solid #38bdf8',
                      minWidth: 235,
                      zIndex: 10,
                    }}
                  >
                    <Typography variant="caption" fontWeight={700} color="primary" display="block">
                      {hoverInfo.cellId} · Site {hoverInfo.siteId}
                    </Typography>
                    <Typography variant="caption" color="text.secondary" display="block">
                      {hoverInfo.vendor} · {hoverInfo.cluster} · {hoverInfo.bandMhz} MHz
                    </Typography>
                    <Typography variant="caption" fontFamily="monospace" display="block" sx={{ mt: 0.5 }}>
                      {formatTimestamp(hoverInfo.tsEpoch, useIst)}
                    </Typography>
                    <Typography variant="caption" display="block" sx={{ mt: 0.25 }}>
                      {metric === 'status'
                        ? `State: ${
                            hoverInfo.val === 2 ? 'DOWN' : hoverInfo.val === 1 ? 'UP' : 'MISSING'
                          }`
                        : metric === 'volume'
                        ? `Volume: ${hoverInfo.val < 0 ? 'MISSING' : `${hoverInfo.val.toFixed(2)} MB`}`
                        : `PRB: ${hoverInfo.val < 0 ? 'MISSING/EMPTY' : `${hoverInfo.val.toFixed(1)}%`}`}
                    </Typography>
                    {hoverInfo.maintTicket && (
                      <Typography variant="caption" color="warning.main" display="block">
                        Maintenance: {hoverInfo.maintTicket}
                      </Typography>
                    )}
                  </Paper>
                )}
              </Box>
            </Box>
          </Box>
        )}
      </Paper>

      {/* Pinned Cell & Sibling Tower Comparison Panel (MUI X LineChart) */}
      {pinnedData && (
        <Paper sx={{ p: 2 }}>
          <Stack direction="row" justifyContent="space-between" alignItems="center" mb={1}>
            <Box>
              <Typography variant="subtitle2" fontWeight={700}>
                Pinned Cell Drill-Down: {pinnedData.target.cell_id} (Site{' '}
                {pinnedData.target.site_id} — {pinnedData.target.vendor} ·{' '}
                {pinnedData.target.cluster})
              </Typography>
              <Typography variant="caption" color="text.secondary">
                Comparing all 3 cells on tower {pinnedData.target.site_id} for metric:{' '}
                <strong>{metric}</strong>
              </Typography>
            </Box>
            <Tooltip title="Close Drill-Down">
              <IconButton size="small" onClick={() => setPinnedCellId(null)}>
                <CloseIcon fontSize="small" />
              </IconButton>
            </Tooltip>
          </Stack>

          <LineChart
            height={230}
            xAxis={[
              {
                scaleType: 'point',
                data: pinnedData.xLabels.map((_, i) => i),
                valueFormatter: (idx) => pinnedData.xLabels[Number(idx)] ?? String(idx),
                tickLabelStyle: { fontSize: 10, fill: '#94a3b8' },
              },
            ]}
            series={pinnedData.siteCells.map((sc, idx) => ({
              id: sc.cell.cell_id,
              label: `${sc.cell.cell_id} (${sc.cell.band_mhz} MHz)`,
              data: pinnedData.seriesByCell[sc.cell.cell_id],
              color: ['#38bdf8', '#f59e0b', '#a78bfa'][idx % 3],
              showMark: false,
            }))}
            grid={{ horizontal: true }}
            margin={{ left: 48, right: 20, top: 28, bottom: 28 }}
          />
        </Paper>
      )}
    </Stack>
  );
};
