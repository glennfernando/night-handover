import React from 'react';
import { Alert, Box, Button } from '@mui/material';

interface ErrorBoundaryState {
  error: Error | null;
}

export class ErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { error: null };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo): void {
    console.error('[NightHandover][UI ErrorBoundary]', error, info);
  }

  render() {
    if (this.state.error) {
      return (
        <Box sx={{ my: 2 }}>
          <Alert
            severity="error"
            action={
              <Button
                color="inherit"
                size="small"
                onClick={() => this.setState({ error: null })}
              >
                Retry
              </Button>
            }
          >
            UI Render Error: {this.state.error.message}
          </Alert>
        </Box>
      );
    }
    return this.props.children;
  }
}
