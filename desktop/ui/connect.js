(() => {
  'use strict';
  const invoke = window.__TAURI__?.core?.invoke;
  const form = document.getElementById('connect-form');
  const urlInput = document.getElementById('server-url');
  const keyInput = document.getElementById('api-key');
  const btn = document.getElementById('connect-btn');
  const status = document.getElementById('status');

  function show(msg, info = false) {
    status.textContent = msg;
    status.hidden = !msg;
    status.classList.toggle('is-info', info);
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

  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    if (typeof invoke !== 'function') {
      show('Tauri IPC bridge unavailable.');
      return;
    }
    const serverUrl = urlInput.value.trim();
    const apiKey = keyInput.value.trim() || null;
    btn.disabled = true;
    show('Connecting…', true);
    try {
      const res = await invoke('probe_and_connect', { serverUrl, apiKey });
      if (!res.ok) {
        show(res.message || 'Could not reach server.');
        btn.disabled = false;
      }
    } catch (err) {
      show(String(err || 'Connection failed.'));
      btn.disabled = false;
    }
  });

  loadInitial();
})();
