(() => {
  'use strict';
  const invoke = window.__TAURI__?.core?.invoke;
  const form = document.getElementById('connect-form');
  const urlInput = document.getElementById('server-url');
  const keyInput = document.getElementById('api-key');
  const btn = document.getElementById('connect-btn');
  const externalBtn = document.getElementById('external-btn');
  const status = document.getElementById('status');

  function show(msg, info = false) {
    status.textContent = msg;
    status.hidden = !msg;
    status.classList.toggle('is-info', info);
  }

  function setBusy(busy) {
    btn.disabled = busy;
    if (externalBtn) externalBtn.disabled = busy;
  }

  async function loadInitial() {
    if (typeof invoke !== 'function') return;
    try {
      const cfg = await invoke('get_config');
      if (cfg && cfg.server_url) {
        urlInput.value = cfg.server_url;
      } else {
        urlInput.value = 'http://127.0.0.1:8097';
      }
      if (cfg && cfg.has_api_key) {
        keyInput.placeholder = 'Saved API key (leave blank to keep)';
      }
    } catch {
      urlInput.value = 'http://127.0.0.1:8097';
    }
  }

  async function connect(externalLogin) {
    if (typeof invoke !== 'function') {
      show('Tauri IPC bridge unavailable.');
      return;
    }
    const serverUrl = urlInput.value.trim();
    const apiKey = keyInput.value.trim() || null;
    if (!serverUrl) {
      show('Enter a server URL first.');
      urlInput.focus();
      return;
    }
    if (externalLogin && !apiKey) {
      show('Enter a Bearer API key (vnd_…) with external access enabled.');
      keyInput.focus();
      return;
    }
    setBusy(true);
    show(externalLogin ? 'Verifying external bridge…' : 'Connecting…', true);
    try {
      const res = await invoke('probe_and_connect', { serverUrl, apiKey, externalLogin });
      if (!res.ok) {
        show(res.message || 'Could not reach server.');
        setBusy(false);
      }
    } catch (err) {
      show(String(err || 'Connection failed.'));
      setBusy(false);
    }
  }

  form.addEventListener('submit', (e) => {
    e.preventDefault();
    connect(false);
  });

  if (externalBtn) {
    externalBtn.addEventListener('click', () => connect(true));
  }

  loadInitial();
})();
