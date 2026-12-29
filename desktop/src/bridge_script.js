// Vundabar Desktop Tauri 2 bridge script (injected on configured server origin).
// Adds hybrid native `mpv` playback button, animated Now Playing mini-dock,
// full `mpv` controls modal (`p`/`P`), toast feedback, and desktop shortcuts.
// Safe under strict CSP: runs as privileged Tauri initialization script and uses
// DOM APIs only (never innerHTML with untrusted data, never eval).
(() => {
  'use strict';
  if (window.__vundabarDesktopInit) return;
  const host = window.location.host;
  if (!host || host === 'tauri.localhost' || window.location.protocol === 'tauri:') return;
  window.__vundabarDesktopInit = true;

  const invoke = (cmd, args) => window.__TAURI__?.core?.invoke(cmd, args);
  if (typeof invoke !== 'function') return;

  let currentNp = null;
  let modalOpen = false;
  let pollTimer = 0;
  let eventListening = false;
  let gotEvent = false;
  let unlistenMpvState = null;
  let toastTimer = 0;
  let navRaf = 0;
  let itemObserver = null;
  let dockRefs = null;
  let modalRefs = null;

  function isEditable(node) {
    if (!node || node.nodeType !== 1) return false;
    const tag = node.tagName;
    return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || Boolean(node.isContentEditable);
  }

  function fmt(ms) {
    if (!Number.isFinite(ms) || ms <= 0) return '0:00';
    const s = Math.floor(ms / 1000);
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const sec = String(s % 60).padStart(2, '0');
    return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${Math.floor(s / 60)}:${sec}`;
  }

  function mk(tag, attrs = {}, ...children) {
    const node = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (v === undefined || v === null || v === false) continue;
      if (k === 'class') node.className = v;
      else if (k === 'onClick') node.addEventListener('click', v);
      else if (k === 'type') node.type = v;
      else node.setAttribute(k, String(v));
    }
    for (const ch of children) {
      if (ch === null || ch === undefined || ch === false) continue;
      node.appendChild(typeof ch === 'string' ? document.createTextNode(ch) : ch);
    }
    return node;
  }

  function injectStyles() {
    if (document.getElementById('vnd-desktop-style')) return;
    const style = document.createElement('style');
    style.id = 'vnd-desktop-style';
    style.textContent = `
      .vnd-dt-dock {
        position: fixed; left: 50%; bottom: 16px; transform: translate3d(-50%, 0, 0);
        z-index: 900; display: flex; align-items: center; gap: 10px; max-width: min(760px, calc(100vw - 24px));
        padding: 8px 14px; border-radius: 999px;
        background: var(--md-sys-color-surface-container-high, #2b2930);
        color: var(--md-sys-color-on-surface, #e6e0e9);
        border: 1px solid var(--md-sys-color-outline-variant, #49454f);
        transition: opacity 200ms cubic-bezier(0.2, 0, 0, 1), transform 220ms cubic-bezier(0.05, 0.7, 0.1, 1);
      }
      .vnd-dt-dock.is-hidden { opacity: 0; transform: translate3d(-50%, 16px, 0); pointer-events: none; }
      .vnd-dt-title { font-size: 13px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 240px; }
      .vnd-dt-time { font-size: 12px; color: var(--md-sys-color-on-surface-variant, #cac4d0); font-variant-numeric: tabular-nums; white-space: nowrap; }
      .vnd-dt-btn {
        min-height: 32px; padding: 4px 12px; border-radius: 999px; cursor: pointer; font-size: 12px; font-weight: 600;
        border: 1px solid var(--md-sys-color-outline, #938f99);
        background: var(--md-sys-color-surface-container-low, #1d1b20);
        color: var(--md-sys-color-on-surface, #e6e0e9);
        transition: background-color 150ms ease, transform 120ms ease;
      }
      .vnd-dt-btn:hover { background: var(--md-sys-color-surface-container-highest, #36343b); }
      .vnd-dt-btn:active { transform: scale(0.96); }
      .vnd-dt-btn--primary {
        border-color: transparent;
        background: var(--md-sys-color-primary, #d0bcff);
        color: var(--md-sys-color-on-primary, #381e72);
      }
      .vnd-dt-btn--danger {
        border-color: transparent;
        background: var(--md-sys-color-error-container, #8c1d18);
        color: var(--md-sys-color-on-error-container, #f9dedc);
      }
      .vnd-dt-backdrop {
        position: fixed; inset: 0; z-index: 950; display: flex; align-items: center; justify-content: center;
        padding: 20px; background: rgba(0, 0, 0, 0.65);
        animation: vnd-dt-fade 160ms ease-out;
      }
      .vnd-dt-panel {
        width: min(720px, 100%); max-height: 88vh; overflow-y: auto; padding: 20px;
        border-radius: 24px; display: flex; flex-direction: column; gap: 14px;
        background: var(--md-sys-color-surface-container, #211f26);
        color: var(--md-sys-color-on-surface, #e6e0e9);
        border: 1px solid var(--md-sys-color-outline-variant, #49454f);
        animation: vnd-dt-pop 200ms cubic-bezier(0.05, 0.7, 0.1, 1);
      }
      .vnd-dt-row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
      .vnd-dt-between { justify-content: space-between; }
      .vnd-dt-card {
        padding: 12px; border-radius: 14px; display: flex; flex-direction: column; gap: 8px;
        background: var(--md-sys-color-surface-container-low, #1d1b20);
        border: 1px solid var(--md-sys-color-outline-variant, #49454f);
      }
      .vnd-dt-chip {
        padding: 5px 11px; border-radius: 999px; font-size: 12px; cursor: pointer;
        border: 1px solid var(--md-sys-color-outline-variant, #49454f);
        background: var(--md-sys-color-surface-container, #211f26);
        color: var(--md-sys-color-on-surface-variant, #cac4d0);
        transition: background-color 150ms ease, border-color 150ms ease, color 150ms ease, transform 120ms ease;
      }
      .vnd-dt-chip:active { transform: scale(0.96); }
      .vnd-dt-chip.is-active {
        border-color: var(--md-sys-color-primary, #d0bcff);
        background: var(--md-sys-color-secondary-container, #4a4458);
        color: var(--md-sys-color-on-secondary-container, #e8def8);
        font-weight: 600;
      }
      .vnd-dt-progress { width: 100%; height: 8px; border-radius: 999px; background: var(--md-sys-color-surface-container-highest, #36343b); overflow: hidden; cursor: pointer; }
      .vnd-dt-progress-fill { width: 100%; height: 100%; background: var(--md-sys-color-primary, #d0bcff); transform-origin: left center; transform: scaleX(0); transition: transform 220ms linear; }
      .vnd-dt-toast {
        position: fixed; right: 20px; bottom: 72px; z-index: 980; padding: 10px 14px; border-radius: 12px;
        background: var(--md-sys-color-inverse-surface, #e6e0e9); color: var(--md-sys-color-inverse-on-surface, #322f35);
        font-size: 13px; font-weight: 500; animation: vnd-dt-pop 160ms ease-out;
      }
      .vnd-dt-player-chip { position: fixed; top: 14px; right: 14px; z-index: 860; }
      @keyframes vnd-dt-fade { from { opacity: 0; } to { opacity: 1; } }
      @keyframes vnd-dt-pop { from { opacity: 0; transform: translateY(10px) scale(0.98); } to { opacity: 1; transform: translateY(0) scale(1); } }
      @media (prefers-reduced-motion: reduce) {
        .vnd-dt-dock, .vnd-dt-btn, .vnd-dt-chip, .vnd-dt-backdrop, .vnd-dt-panel, .vnd-dt-toast, .vnd-dt-progress-fill { transition: none; animation: none; }
      }
    `;
    (document.head || document.documentElement).appendChild(style);
  }

  function showToast(msg) {
    injectStyles();
    let el = document.getElementById('vnd-dt-toast');
    if (el) el.remove();
    el = mk('div', { id: 'vnd-dt-toast', class: 'vnd-dt-toast', role: 'status' }, msg);
    document.body.appendChild(el);
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.remove(), 3200);
  }

  function npKey(np) {
    if (!np) return '';
    return [
      np.item_id ?? '',
      np.title ?? '',
      np.position_ms ?? 0,
      np.duration_ms ?? 0,
      np.paused ? 1 : 0,
      np.muted ? 1 : 0,
      Math.round(np.volume ?? 0),
      Number(np.speed ?? 1).toFixed(2),
      Number(np.sub_delay_secs ?? 0).toFixed(2),
      np.selected_aid ?? 0,
      np.selected_sid ?? 0,
      np.current_chapter ?? -1,
      np.playback_mode ?? '',
      np.last_error ?? '',
      np.next_item_title ?? '',
      np.fallback_hls_url ?? '',
      (np.audio_tracks || []).length,
      (np.sub_tracks || []).length,
      (np.chapters || []).length,
      (np.skip_segments || []).length,
    ].join('|');
  }

  function modalStructKey(np) {
    if (!np) return '';
    const activeSeg = (np.skip_segments || []).find((s) => np.position_ms >= s.start_ms && np.position_ms < s.end_ms);
    return [
      np.item_id ?? '',
      np.title ?? '',
      np.playback_mode ?? '',
      np.last_error ?? '',
      np.next_item_title ?? '',
      np.fallback_hls_url ?? '',
      activeSeg ? activeSeg.kind : '',
      (np.audio_tracks || []).map((t) => t.id).join(','),
      (np.sub_tracks || []).map((t) => t.id).join(','),
      (np.chapters || []).map((c) => c.index).join(','),
    ].join('|');
  }

  function applyState(next) {
    const normalized = next ?? null;
    const changed = npKey(normalized) !== npKey(currentNp);
    currentNp = normalized;
    if (!normalized) modalOpen = false;
    if (changed) {
      renderDock();
      renderModal();
    }
  }

  function schedulePoll(delayMs) {
    clearTimeout(pollTimer);
    if (eventListening) {
      pollTimer = 0;
      return;
    }
    pollTimer = setTimeout(() => syncState(true, false), delayMs);
  }

  async function playInMpv(itemId, startSecs = 0, forceTranscode = false) {
    try {
      showToast('Launching native mpv…');
      const np = await invoke('mpv_play', {
        req: { item_id: itemId, start_secs: startSecs, force_transcode: forceTranscode },
      });
      currentNp = np;
      modalOpen = true;
      renderDock();
      renderModal();
      if (!eventListening) schedulePoll(currentNp ? 5000 : 15000);
    } catch (err) {
      showToast(String(err || 'Failed to launch mpv'));
    }
  }

  async function ctrl(action) {
    try {
      currentNp = await invoke('mpv_control', { req: action });
      if (!currentNp) modalOpen = false;
      renderDock();
      renderModal();
      if (!eventListening) schedulePoll(currentNp ? 5000 : 15000);
    } catch (err) {
      showToast(String(err || 'mpv control failed'));
    }
  }

  function renderDock() {
    if (!document.body) return;
    injectStyles();
    if (!currentNp) {
      if (dockRefs && dockRefs.root.isConnected) dockRefs.root.classList.add('is-hidden');
      return;
    }
    if (!dockRefs || !dockRefs.root.isConnected) {
      const title = mk('span', { class: 'vnd-dt-title' });
      const time = mk('span', { class: 'vnd-dt-time' });
      const toggleBtn = mk('button', { type: 'button', class: 'vnd-dt-btn vnd-dt-btn--primary', onClick: () => ctrl({ action: 'toggle_pause' }) });
      const root = mk('div', { id: 'vnd-dt-dock', class: 'vnd-dt-dock is-hidden' },
        title,
        time,
        mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => { modalOpen = !modalOpen; renderModal(); } }, 'Controls (P)'),
        toggleBtn,
        mk('button', { type: 'button', class: 'vnd-dt-btn vnd-dt-btn--danger', onClick: () => ctrl({ action: 'stop' }) }, 'Stop'),
      );
      document.body.appendChild(root);
      dockRefs = { root, title, time, toggleBtn };
      requestAnimationFrame(() => root.classList.remove('is-hidden'));
    } else {
      dockRefs.root.classList.remove('is-hidden');
    }
    dockRefs.title.textContent = currentNp.title || 'mpv';
    dockRefs.time.textContent = `${fmt(currentNp.position_ms)} / ${fmt(currentNp.duration_ms)}`;
    dockRefs.toggleBtn.textContent = currentNp.paused ? 'Resume' : 'Pause';
  }

  function updateModalInPlace(np) {
    if (!modalRefs) return false;
    if (modalRefs.structKey !== modalStructKey(np)) return false;
    const frac = np.duration_ms > 0 ? Math.max(0, Math.min(1, np.position_ms / np.duration_ms)) : 0;
    modalRefs.progressFill.style.transform = `scaleX(${frac.toFixed(4)})`;
    modalRefs.posLabel.textContent = fmt(np.position_ms);
    modalRefs.durLabel.textContent = fmt(np.duration_ms);
    modalRefs.pauseBtn.textContent = np.paused ? '▶ Resume' : '⏸ Pause';
    modalRefs.volLabel.textContent = `Volume: ${np.muted ? 'Muted' : `${Math.round(np.volume)}%`}`;
    modalRefs.muteChip.classList.toggle('is-active', Boolean(np.muted));
    modalRefs.speedLabel.textContent = `Speed: ${Number(np.speed).toFixed(2)}×`;
    for (const [rate, chip] of modalRefs.speedChips) {
      chip.classList.toggle('is-active', Math.abs(np.speed - rate) < 0.05);
    }
    modalRefs.subDelayLabel.textContent = `Sub delay: ${Number(np.sub_delay_secs).toFixed(2)}s`;
    for (const [id, chip] of modalRefs.audioChips) {
      const tr = (np.audio_tracks || []).find((t) => t.id === id);
      chip.classList.toggle('is-active', Boolean((tr && tr.selected) || np.selected_aid === id));
    }
    if (modalRefs.subOffChip) modalRefs.subOffChip.classList.toggle('is-active', !np.selected_sid);
    for (const [id, chip] of modalRefs.subChips) {
      const tr = (np.sub_tracks || []).find((t) => t.id === id);
      chip.classList.toggle('is-active', Boolean((tr && tr.selected) || np.selected_sid === id));
    }
    for (const [idx, chip] of modalRefs.chapterChips) {
      chip.classList.toggle('is-active', np.current_chapter === idx);
    }
    return true;
  }

  function renderModal() {
    if (!modalOpen || !currentNp || !document.body) {
      if (modalRefs && modalRefs.backdrop.isConnected) modalRefs.backdrop.remove();
      modalRefs = null;
      return;
    }
    if (modalRefs && modalRefs.backdrop.isConnected && updateModalInPlace(currentNp)) return;
    if (modalRefs && modalRefs.backdrop.isConnected) modalRefs.backdrop.remove();
    modalRefs = null;
    injectStyles();

    const np = currentNp;
    const frac = np.duration_ms > 0 ? Math.max(0, Math.min(1, np.position_ms / np.duration_ms)) : 0;
    const progressFill = mk('div', { class: 'vnd-dt-progress-fill' });
    progressFill.style.transform = `scaleX(${frac.toFixed(4)})`;
    const bar = mk('div', { class: 'vnd-dt-progress' }, progressFill);
    bar.addEventListener('click', (e) => {
      if (!currentNp || currentNp.duration_ms <= 0) return;
      const rect = bar.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / Math.max(1, rect.width)));
      ctrl({ action: 'seek_absolute', pos_secs: (currentNp.duration_ms / 1000) * ratio });
    });

    const posLabel = mk('span', { class: 'vnd-dt-time' }, fmt(np.position_ms));
    const durLabel = mk('span', { class: 'vnd-dt-time' }, fmt(np.duration_ms));
    const pauseBtn = mk('button', { type: 'button', class: 'vnd-dt-btn vnd-dt-btn--primary', onClick: () => ctrl({ action: 'toggle_pause' }) }, np.paused ? '▶ Resume' : '⏸ Pause');
    const activeSeg = (np.skip_segments || []).find((s) => np.position_ms >= s.start_ms && np.position_ms < s.end_ms);
    const transport = mk('div', { class: 'vnd-dt-row' },
      mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'seek_relative', delta_secs: -30 }) }, '−30s'),
      mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'seek_relative', delta_secs: -10 }) }, '−10s'),
      pauseBtn,
      mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'seek_relative', delta_secs: 10 }) }, '+10s'),
      mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'seek_relative', delta_secs: 30 }) }, '+30s'),
      activeSeg && mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'seek_absolute', pos_secs: activeSeg.end_ms / 1000 }) }, `Skip ${activeSeg.kind}`),
    );

    const volLabel = mk('span', {}, `Volume: ${np.muted ? 'Muted' : `${Math.round(np.volume)}%`}`);
    const muteChip = mk('button', { type: 'button', class: `vnd-dt-chip${np.muted ? ' is-active' : ''}`, onClick: () => ctrl({ action: 'toggle_mute' }) }, 'Mute');
    const speedLabel = mk('span', {}, `Speed: ${Number(np.speed).toFixed(2)}×`);
    const speedChips = [0.75, 1, 1.25, 1.5, 2].map((rate) => [
      rate,
      mk('button', { type: 'button', class: `vnd-dt-chip${Math.abs(np.speed - rate) < 0.05 ? ' is-active' : ''}`, onClick: () => ctrl({ action: 'set_speed', speed: rate }) }, `${rate}×`),
    ]);
    const subDelayLabel = mk('span', {}, `Sub delay: ${Number(np.sub_delay_secs).toFixed(2)}s`);

    const panel = mk('div', { class: 'vnd-dt-panel', role: 'dialog', 'aria-label': 'mpv controls' },
      mk('div', { class: 'vnd-dt-row vnd-dt-between' },
        mk('strong', {}, `${np.title} (${np.playback_mode === 'hls' ? 'HLS' : 'Direct'} · mpv)`),
        mk('div', { class: 'vnd-dt-row' },
          mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => { modalOpen = false; renderModal(); } }, 'Hide (P)'),
          mk('button', { type: 'button', class: 'vnd-dt-btn vnd-dt-btn--danger', onClick: () => ctrl({ action: 'stop' }) }, 'Stop'),
        ),
      ),
      np.last_error && mk('div', { class: 'vnd-dt-card' }, `mpv error: ${np.last_error}`),
      bar,
      mk('div', { class: 'vnd-dt-row vnd-dt-between' }, posLabel, durLabel),
      transport,
      mk('div', { class: 'vnd-dt-card' },
        mk('div', { class: 'vnd-dt-row vnd-dt-between' },
          volLabel,
          mk('div', { class: 'vnd-dt-row' },
            muteChip,
            mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'set_volume', volume: Math.max(0, (currentNp?.volume ?? 100) - 10) }) }, '−10'),
            mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'set_volume', volume: Math.min(150, (currentNp?.volume ?? 100) + 10) }) }, '+10'),
          ),
        ),
        mk('div', { class: 'vnd-dt-row vnd-dt-between' },
          speedLabel,
          mk('div', { class: 'vnd-dt-row' }, ...speedChips.map(([, chip]) => chip)),
        ),
        mk('div', { class: 'vnd-dt-row vnd-dt-between' },
          subDelayLabel,
          mk('div', { class: 'vnd-dt-row' },
            mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'set_subtitle_delay', delay_secs: (currentNp?.sub_delay_secs ?? 0) - 0.25 }) }, '−0.25s'),
            mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'set_subtitle_delay', delay_secs: 0 }) }, '0s'),
            mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'set_subtitle_delay', delay_secs: (currentNp?.sub_delay_secs ?? 0) + 0.25 }) }, '+0.25s'),
          ),
        ),
      ),
    );

    const audioChips = [];
    const subChips = [];
    let subOffChip = null;
    if ((np.audio_tracks || []).length || (np.sub_tracks || []).length) {
      const tracks = mk('div', { class: 'vnd-dt-card' });
      if (np.audio_tracks.length) {
        tracks.appendChild(mk('span', { class: 'vnd-dt-time' }, 'Audio'));
        tracks.appendChild(mk('div', { class: 'vnd-dt-row' }, ...np.audio_tracks.map((tr) => {
          const chip = mk('button', { type: 'button', class: `vnd-dt-chip${tr.selected || np.selected_aid === tr.id ? ' is-active' : ''}`, onClick: () => ctrl({ action: 'set_audio_track', aid: tr.id }) }, `${tr.lang || 'und'} ${tr.title || tr.codec || 'Audio'}`);
          audioChips.push([tr.id, chip]);
          return chip;
        })));
      }
      if (np.sub_tracks.length) {
        tracks.appendChild(mk('span', { class: 'vnd-dt-time' }, 'Subtitles'));
        subOffChip = mk('button', { type: 'button', class: `vnd-dt-chip${!np.selected_sid ? ' is-active' : ''}`, onClick: () => ctrl({ action: 'set_subtitle_track', sid: 0 }) }, 'Off');
        tracks.appendChild(mk('div', { class: 'vnd-dt-row' },
          subOffChip,
          ...np.sub_tracks.map((tr) => {
            const chip = mk('button', { type: 'button', class: `vnd-dt-chip${tr.selected || np.selected_sid === tr.id ? ' is-active' : ''}`, onClick: () => ctrl({ action: 'set_subtitle_track', sid: tr.id }) }, `${tr.lang || 'und'} ${tr.title || tr.codec || 'Sub'}`);
            subChips.push([tr.id, chip]);
            return chip;
          }),
        ));
      }
      panel.appendChild(tracks);
    }

    const chapterChips = [];
    if ((np.chapters || []).length) {
      panel.appendChild(mk('div', { class: 'vnd-dt-card' },
        mk('span', { class: 'vnd-dt-time' }, 'Chapters'),
        mk('div', { class: 'vnd-dt-row' }, ...np.chapters.map((ch) => {
          const chip = mk('button', { type: 'button', class: `vnd-dt-chip${np.current_chapter === ch.index ? ' is-active' : ''}`, onClick: () => ctrl({ action: 'jump_chapter', chapter_idx: ch.index }) }, `${ch.title} · ${fmt(ch.start_ms)}`);
          chapterChips.push([ch.index, chip]);
          return chip;
        })),
      ));
    }

    const footer = mk('div', { class: 'vnd-dt-row vnd-dt-between' });
    if (np.fallback_hls_url && np.playback_mode !== 'hls') {
      footer.appendChild(mk('button', { type: 'button', class: 'vnd-dt-btn', onClick: () => ctrl({ action: 'switch_fallback_hls' }) }, 'Switch to HLS'));
    }
    if (np.next_item_title) {
      footer.appendChild(mk('button', { type: 'button', class: 'vnd-dt-btn vnd-dt-btn--primary', onClick: () => ctrl({ action: 'play_next' }) }, `Next: ${np.next_item_title} ›`));
    }
    if (footer.childNodes.length) panel.appendChild(footer);

    const backdrop = mk('div', { id: 'vnd-dt-backdrop', class: 'vnd-dt-backdrop' }, panel);
    backdrop.addEventListener('click', (e) => {
      if (e.target === backdrop) { modalOpen = false; renderModal(); }
    });
    panel.addEventListener('click', (e) => e.stopPropagation());
    document.body.appendChild(backdrop);
    modalRefs = {
      backdrop,
      structKey: modalStructKey(np),
      progressFill,
      posLabel,
      durLabel,
      pauseBtn,
      volLabel,
      muteChip,
      speedLabel,
      speedChips,
      subDelayLabel,
      audioChips,
      subOffChip,
      subChips,
      chapterChips,
    };
  }

  function stopItemObserver() {
    if (itemObserver) {
      itemObserver.disconnect();
      itemObserver = null;
    }
  }

  function injectMpvTrigger() {
    if (!document.body) return;
    injectStyles();
    const path = window.location.pathname;
    const itemMatch = /^\/watch\/item\/(\d+)$/.exec(path);
    const playMatch = /^\/watch\/play\/(\d+)$/.exec(path);
    const existingChip = document.getElementById('vnd-dt-player-chip');
    if (playMatch) {
      const id = Number(playMatch[1]);
      if (!existingChip) {
        const chip = mk('button', {
          id: 'vnd-dt-player-chip',
          type: 'button',
          class: 'vnd-dt-btn vnd-dt-btn--primary vnd-dt-player-chip',
          onClick: () => playInMpv(id, 0, false),
        }, 'Open in mpv');
        document.body.appendChild(chip);
      }
    } else if (existingChip) {
      existingChip.remove();
    }

    if (itemMatch) {
      const id = Number(itemMatch[1]);
      if (document.getElementById('vnd-dt-detail-mpv')) {
        stopItemObserver();
        return;
      }
      const actions = document.querySelector('.watch-hero-actions, .detail-actions');
      if (actions) {
        const btn = mk('button', {
          id: 'vnd-dt-detail-mpv',
          type: 'button',
          class: 'btn btn--tonal',
          onClick: () => playInMpv(id, 0, false),
        }, 'Play in mpv');
        actions.appendChild(btn);
        stopItemObserver();
        return;
      }
      if (!itemObserver) {
        const scope = document.getElementById('main-content') || document.body;
        itemObserver = new MutationObserver(() => scheduleNavCheck());
        itemObserver.observe(scope, { childList: true, subtree: true });
      }
    } else {
      stopItemObserver();
    }
  }

  function scheduleNavCheck() {
    if (navRaf) return;
    navRaf = requestAnimationFrame(() => {
      navRaf = 0;
      injectMpvTrigger();
    });
  }

  async function syncState(repeat = true, initial = false) {
    if (repeat && eventListening) return;
    if (document.hidden && !currentNp) {
      if (repeat && !eventListening) schedulePoll(15000);
      return;
    }
    try {
      const next = await invoke('mpv_state');
      if (initial && gotEvent) return;
      applyState(next);
    } catch {
      /* ignore transient poll error */
    }
    if (repeat && !eventListening) schedulePoll(currentNp || modalOpen ? 5000 : 15000);
  }

  async function subscribeMpvState() {
    const eventListen = window.__TAURI__?.event?.listen;
    if (typeof eventListen !== 'function') {
      schedulePoll(5000);
      return;
    }
    try {
      const unlisten = await eventListen('mpv-state', (event) => {
        gotEvent = true;
        applyState(event?.payload ?? null);
      });
      unlistenMpvState = typeof unlisten === 'function' ? unlisten : null;
      eventListening = true;
      clearTimeout(pollTimer);
      pollTimer = 0;
    } catch {
      eventListening = false;
      schedulePoll(5000);
    }
  }

  window.vundabarDesktop = { playInMpv, ctrl, showToast, openConnectScreen: () => invoke('open_connect_screen') };

  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.shiftKey && (e.key === 'S' || e.key === 's')) {
      e.preventDefault();
      invoke('open_connect_screen');
      return;
    }
    if (e.key === 'F11') {
      e.preventDefault();
      invoke('set_fullscreen', {});
      return;
    }
    if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); window.history.back(); return; }
    if (e.altKey && e.key === 'ArrowRight') { e.preventDefault(); window.history.forward(); return; }
    if (e.ctrlKey && !e.shiftKey && (e.key === 'r' || e.key === 'R')) { e.preventDefault(); window.location.reload(); return; }
    if (e.key === 'Escape' && modalOpen) { e.preventDefault(); modalOpen = false; renderModal(); return; }
    if (!e.ctrlKey && !e.metaKey && !e.altKey && !isEditable(e.target) && (e.key === 'p' || e.key === 'P')) {
      if (!currentNp) {
        showToast('Nothing playing in mpv');
        return;
      }
      e.preventDefault();
      modalOpen = !modalOpen;
      renderModal();
      return;
    }
    if (modalOpen && currentNp && !e.ctrlKey && !e.metaKey && !e.altKey && !isEditable(e.target)) {
      if (e.key === ' ') { e.preventDefault(); ctrl({ action: 'toggle_pause' }); }
      else if (e.key === 'ArrowLeft') { e.preventDefault(); ctrl({ action: 'seek_relative', delta_secs: e.shiftKey ? -30 : -10 }); }
      else if (e.key === 'ArrowRight') { e.preventDefault(); ctrl({ action: 'seek_relative', delta_secs: e.shiftKey ? 30 : 10 }); }
      else if (e.key === 'm' || e.key === 'M') { e.preventDefault(); ctrl({ action: 'toggle_mute' }); }
    }
  }, true);

  function hookHistory() {
    for (const method of ['pushState', 'replaceState']) {
      const orig = window.history[method];
      if (typeof orig !== 'function') continue;
      window.history[method] = function patchedHistory(...args) {
        const out = orig.apply(this, args);
        scheduleNavCheck();
        return out;
      };
    }
  }

  function start() {
    hookHistory();
    injectMpvTrigger();
    window.addEventListener('popstate', scheduleNavCheck);
    window.addEventListener('beforeunload', () => {
      if (unlistenMpvState) {
        unlistenMpvState();
        unlistenMpvState = null;
      }
      clearTimeout(pollTimer);
    }, { once: true });
    document.addEventListener('visibilitychange', () => {
      if (document.hidden) return;
      if (eventListening) syncState(false, false);
      else schedulePoll(500);
    });
    syncState(false, true);
    subscribeMpvState();
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true });
  else start();
})();
