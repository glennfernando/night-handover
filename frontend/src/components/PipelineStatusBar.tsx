import React from 'react';
import {
  AppBar,
  Box,
  Button,
  Chip,
  LinearProgress,
  MenuItem,
  Select,
  Stack,
  Toolbar,
  Tooltip,
  Typography,
} from '@mui/material';
import CellTowerIcon from '@mui/icons-material/CellTower';
import PlayArrowIcon from '@mui/icons-material/PlayArrow';
import ReplayIcon from '@mui/icons-material/Replay';
import CheckCircleIcon from '@mui/icons-material/CheckCircle';
import ErrorOutlineIcon from '@mui/icons-material/ErrorOutline';
import SyncIcon from '@mui/icons-material/Sync';
import type { PipelineProgress } from '../types';

interface PipelineStatusBarProps {
  progress: PipelineProgress | null;
  sseConnected: boolean;
  workerCount: number;
  onWorkerCountChange: (w: number) => void;
  onRerunBaseline: () => void;
  onOpenReplayTab: () => void;
  isReplaying: boolean;
}

export const PipelineStatusBar: React.FC<PipelineStatusBarProps> = ({
  progress,
  sseConnected,
  workerCount,
  onWorkerCountChange,
  onRerunBaseline,
  onOpenReplayTab,
  isReplaying,
}) => {
  const phase = progress?.phase ?? 'idle';
  const isRunning = phase === 'streaming' || phase === 'finalizing' || isReplaying;

  const phaseChip = () => {
    switch (phase) {
      case 'done':
        return (
          <Chip
            size="small"
            color="success"
            icon={<CheckCircleIcon />}
            label={`DONE (${progress?.elapsed_ms ?? 0}ms)`}
            sx={{ fontWeight: 700 }}
          />
        );
      case 'error':
        return (
          <Chip
            size="small"
            color="error"
            icon={<ErrorOutlineIcon />}
            label="ERROR"
            sx={{ fontWeight: 700 }}
          />
        );
      case 'streaming':
      case 'finalizing':
        return (
          <Chip
            size="small"
            color="warning"
            icon={<SyncIcon />}
            label={phase.toUpperCase()}
            sx={{ fontWeight: 700 }}
          />
        );
      default:
        return <Chip size="small" label="IDLE" variant="outlined" />;
    }
  };

  return (
    <AppBar
      position="sticky"
      color="default"
      elevation={0}
      sx={{
        bgcolor: '#0f172a',
        borderBottom: '1px solid rgba(148, 163, 184, 0.2)',
      }}
    >
      <Toolbar variant="dense" sx={{ gap: 2, flexWrap: 'wrap', py: 0.75 }}>
        <Stack direction="row" spacing={1} alignItems="center">
          <CellTowerIcon color="primary" />
          <Typography variant="subtitle1" fontWeight={700} noWrap>
            Night Handover Console
          </Typography>
          {phaseChip()}
        </Stack>

        <Stack
          direction="row"
          spacing={1.5}
          alignItems="center"
          sx={{ flexGrow: 1, flexWrap: 'wrap' }}
        >
          <Tooltip title="SSE Live Stream">
            <Chip
              size="small"
              variant="outlined"
              color={sseConnected ? 'primary' : 'default'}
              label={sseConnected ? 'SSE Live' : 'SSE Reconnecting'}
            />
          </Tooltip>

          <Typography variant="caption" color="text.secondary">
            Read: <strong>{(progress?.rows_read ?? 0).toLocaleString()}</strong>
          </Typography>
          <Typography variant="caption" color="text.secondary">
            Finalised (A1):{' '}
            <strong style={{ color: '#38bdf8' }}>
              {(progress?.rows_finalised ?? 0).toLocaleString()}
            </strong>
          </Typography>
          <Typography variant="caption" color="text.secondary">
            Dups dropped: <strong>{(progress?.duplicates_dropped ?? 0).toLocaleString()}</strong>
          </Typography>
          <Typography variant="caption" color="text.secondary">
            Backpressure: <strong>{progress?.backpressure_events ?? 0}</strong>
          </Typography>
          {progress?.watermark_iso && (
            <Typography variant="caption" color="text.secondary">
              Watermark: <strong>{progress.watermark_iso}</strong>
            </Typography>
          )}
        </Stack>

        <Stack direction="row" spacing={1} alignItems="center">
          <Typography variant="caption" color="text.secondary">
            Workers:
          </Typography>
          <Select
            size="small"
            value={workerCount}
            onChange={(e) => onWorkerCountChange(Number(e.target.value))}
            disabled={isRunning}
            sx={{ height: 28, fontSize: 12, minWidth: 64 }}
          >
            {[1, 2, 4, 8, 16].map((n) => (
              <MenuItem key={n} value={n}>
                {n}
              </MenuItem>
            ))}
          </Select>

          <Button
            size="small"
            variant="outlined"
            startIcon={<PlayArrowIcon />}
            onClick={onRerunBaseline}
            disabled={isRunning}
          >
            Stream Run
          </Button>
          <Button
            size="small"
            variant="contained"
            startIcon={<ReplayIcon />}
            onClick={onOpenReplayTab}
          >
            Replay / Change Request
          </Button>
        </Stack>
      </Toolbar>
      {isRunning && (
        <Box sx={{ width: '100%' }}>
          <LinearProgress color="primary" />
        </Box>
      )}
    </AppBar>
  );
};
