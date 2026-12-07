// Notra Web API Client + Real-Time WebSocket Event Bridge

export async function dispatch(cmd, args = undefined) {
  const body = args === undefined ? { cmd } : { cmd, args };
  const res = await fetch('/api/v1/dispatch', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status}: ${await res.text()}`);
  }
  const payload = await res.json();
  if (!payload.ok) {
    throw new Error(payload.error || 'Command failed');
  }
  return payload.data;
}

export async function getSyncConfig() {
  const res = await fetch('/api/v1/sync/config');
  if (!res.ok) throw new Error('Failed to load Neon sync config');
  return res.json();
}

export async function configureNeon({ connection_string, mode, test_connection = true, sync_immediately = false }) {
  const res = await fetch('/api/v1/sync/configure', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ connection_string, mode, test_connection, sync_immediately }),
  });
  const payload = await res.json();
  if (!payload.ok) {
    throw new Error(payload.error || 'Neon configuration failed');
  }
  return payload.data;
}

export async function uploadBlob(workspaceId, file) {
  const form = new FormData();
  form.append('file', file, file.name);
  const res = await fetch(`/api/v1/blobs/${encodeURIComponent(workspaceId)}`, {
    method: 'POST',
    body: form,
  });
  const payload = await res.json();
  if (!payload.ok) {
    throw new Error(payload.error || 'Upload failed');
  }
  return payload.data; // { meta, url }
}

export function connectEventStream(onEvent) {
  let ws = null;
  let closed = false;
  let retryMs = 1000;

  function connect() {
    if (closed) return;
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    ws = new WebSocket(`${proto}//${location.host}/api/v1/ws`);
    ws.onopen = () => {
      retryMs = 1000;
    };
    ws.onmessage = (evt) => {
      try {
        const parsed = JSON.parse(evt.data);
        onEvent(parsed);
      } catch (_) {}
    };
    ws.onclose = () => {
      if (!closed) {
        setTimeout(connect, retryMs);
        retryMs = Math.min(retryMs * 1.8, 10000);
      }
    };
    ws.onerror = () => {
      try { ws.close(); } catch (_) {}
    };
  }

  connect();
  return () => {
    closed = true;
    if (ws) ws.close();
  };
}
