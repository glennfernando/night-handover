import React, { useState } from 'react';
import {
  Alert,
  Box,
  Button,
  Chip,
  Grid2 as Grid,
  Paper,
  Stack,
  Typography,
} from '@mui/material';
import UploadFileIcon from '@mui/icons-material/UploadFile';
import PlayArrowIcon from '@mui/icons-material/PlayArrow';
import CheckCircleIcon from '@mui/icons-material/CheckCircle';
import type { UploadedFileInfo, UploadedFilesStatus } from '../types';
import { formatBytes, type UploadCsvKind } from '../api';

interface RuntimeUploadPanelProps {
  files: UploadedFilesStatus | null;
  isBusy: boolean;
  onUploadFile: (kind: UploadCsvKind, file: File) => Promise<void>;
  onRunPipeline: () => void;
}

export const RuntimeUploadPanel: React.FC<RuntimeUploadPanelProps> = ({
  files,
  isBusy,
  onUploadFile,
  onRunPipeline,
}) => {
  const [uploadingKind, setUploadingKind] = useState<UploadCsvKind | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const slots: {
    kind: UploadCsvKind;
    title: string;
    required: boolean;
    info?: UploadedFileInfo;
    hint: string;
  }[] = [
    {
      kind: 'kpi_5min',
      title: 'kpi_5min.csv',
      required: true,
      info: files?.kpi_5min,
      hint: 'Primary streaming KPI feed (required)',
    },
    {
      kind: 'cells',
      title: 'cells.csv',
      required: false,
      info: files?.cells,
      hint: 'Cell metadata: site, cluster, vendor, band, status',
    },
    {
      kind: 'maintenance',
      title: 'maintenance.csv',
      required: false,
      info: files?.maintenance,
      hint: 'Planned maintenance windows in IST',
    },
    {
      kind: 'kpi_late',
      title: 'kpi_late.csv',
      required: false,
      info: files?.kpi_late,
      hint: 'Section 14 late rows for incremental change request',
    },
  ];

  const handleSelect = async (kind: UploadCsvKind, fileList: FileList | null) => {
    const file = fileList?.[0];
    if (!file) return;
    setErrorMsg(null);
    setUploadingKind(kind);
    try {
      await onUploadFile(kind, file);
    } catch (err) {
      setErrorMsg((err as Error).message);
    } finally {
      setUploadingKind(null);
    }
  };

  return (
    <Paper sx={{ p: 2.5, mb: 2 }}>
      <Stack
        direction="row"
        justifyContent="space-between"
        alignItems="center"
        flexWrap="wrap"
        gap={1.5}
        mb={2}
      >
        <Box>
          <Typography variant="subtitle1" fontWeight={700}>
            Runtime CSV Inputs (No Hardcoded Files)
          </Typography>
          <Typography variant="caption" color="text.secondary">
            Upload `.csv` inputs directly into the streaming session, then start the multi-worker pipeline.
          </Typography>
        </Box>
        <Button
          variant="contained"
          color="primary"
          startIcon={<PlayArrowIcon />}
          disabled={!files?.ready_to_run || isBusy || uploadingKind !== null}
          onClick={onRunPipeline}
        >
          {isBusy ? 'Streaming Pipeline...' : 'Stream & Analyze Uploaded CSVs'}
        </Button>
      </Stack>

      {errorMsg && (
        <Alert severity="error" sx={{ mb: 2 }}>
          {errorMsg}
        </Alert>
      )}

      <Grid container spacing={1.5}>
        {slots.map((slot) => {
          const present = slot.info?.present ?? false;
          const busyThis = uploadingKind === slot.kind;
          return (
            <Grid key={slot.kind} size={{ xs: 12, sm: 6, lg: 3 }}>
              <Box
                sx={{
                  p: 1.5,
                  borderRadius: 1.5,
                  bgcolor: '#0f172a',
                  border: present
                    ? '1px solid rgba(34, 197, 94, 0.45)'
                    : '1px dashed rgba(148, 163, 184, 0.35)',
                  height: '100%',
                  display: 'flex',
                  flexDirection: 'column',
                  justifyContent: 'space-between',
                  gap: 1,
                }}
              >
                <Box>
                  <Stack direction="row" justifyContent="space-between" alignItems="center" mb={0.5}>
                    <Typography variant="body2" fontWeight={700} fontFamily="monospace">
                      {slot.title}
                    </Typography>
                    {present ? (
                      <Chip
                        size="small"
                        color="success"
                        icon={<CheckCircleIcon />}
                        label={formatBytes(slot.info?.size_bytes ?? 0)}
                      />
                    ) : (
                      <Chip
                        size="small"
                        variant="outlined"
                        label={slot.required ? 'Required' : 'Optional'}
                      />
                    )}
                  </Stack>
                  <Typography variant="caption" color="text.secondary" display="block">
                    {slot.hint}
                  </Typography>
                  {slot.info?.checksum_fnv64 && (
                    <Typography
                      variant="caption"
                      color="text.secondary"
                      fontFamily="monospace"
                      display="block"
                      sx={{ mt: 0.5, fontSize: 10.5 }}
                    >
                      fnv64: {slot.info.checksum_fnv64}
                    </Typography>
                  )}
                </Box>

                <Button
                  size="small"
                  variant={present ? 'outlined' : 'contained'}
                  component="label"
                  startIcon={<UploadFileIcon />}
                  disabled={busyThis || isBusy}
                >
                  {busyThis ? 'Uploading...' : present ? 'Replace CSV' : 'Select CSV'}
                  <input
                    type="file"
                    accept=".csv,.tsv,.txt"
                    hidden
                    onChange={(e) => {
                      void handleSelect(slot.kind, e.target.files);
                      e.target.value = '';
                    }}
                  />
                </Button>
              </Box>
            </Grid>
          );
        })}
      </Grid>
    </Paper>
  );
};
