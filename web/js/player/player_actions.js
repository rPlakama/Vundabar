// Vundabar Web Shell — player actions that span engine + UI: account/device
// preferences, quality, subtitle timing/style, chapter/speed shortcuts, the
// track picker, More/chapter/shortcut dialogs, and Up-Next handoff.

import { clamp } from './player_media_clock.js';
import { t } from '../core/i18n.js';
import { openChaptersDialog, openMoreMenu as openMoreMenuDialog, openShortcutsDialog } from './player_menus.js';
import {
  PLAYBACK_SPEEDS,
  QUALITY_OPTIONS,
  SUBTITLE_STYLES,
  buildTrackHandoff as composeTrackHandoff,
  consumeTrackHandoff,
  getCachedPlaybackPreferences,
  getDevicePreferences,
  normalizePlaybackPreferences,
  toEnginePreferences,
  updateDevicePreferences,
  writeTrackHandoff,
} from './player_preferences.js';
import { openTrackPicker } from './track_picker.js';

export function createPlayerActions({
  stage,
  getEngine,
  getDetail,
  getTrackState,
  showOsd,
  revealControls,
  scheduleIdle,
  setStats,
  pipSupported,
  togglePip,
  navigate,
} = {}) {
  let devicePrefs = getDevicePreferences();
  let accountPrefs = getCachedPlaybackPreferences();
  let carriedPrefs = null;
  let handoffApplied = false;
  let effectivePrefs = mergeSessionPreferences(accountPrefs, null);
  let manualAudio = false;
  let manualSubtitle = false;
  let lastSubtitleIndex = null;
  let trackPicker = null;
  let moreMenu = null;
  let extraDialog = null;

  const engine = () => (typeof getEngine === 'function' ? getEngine() : null);
  const detail = () => (typeof getDetail === 'function' ? getDetail() : null);
  const trackState = () => (typeof getTrackState === 'function' ? getTrackState() : {}) || {};
  const osd = (text) => {
    if (typeof showOsd === 'function') showOsd(text);
  };

  function mergeSessionPreferences(base, carried) {
    const merged = normalizePlaybackPreferences(base);
    if (!carried || typeof carried !== 'object') return merged;
    if (Object.prototype.hasOwnProperty.call(carried, 'audio_language')) merged.audio_language = carried.audio_language;
    if (Object.prototype.hasOwnProperty.call(carried, 'subtitle_language')) merged.subtitle_language = carried.subtitle_language;
    if (Object.prototype.hasOwnProperty.call(carried, 'subtitle_mode')) merged.subtitle_mode = carried.subtitle_mode;
    return merged;
  }

  function applySubtitleStyle() {
    if (!stage) return;
    stage.dataset.subtitleStyle = devicePrefs.subtitleStyle;
    stage.dataset.subSize = devicePrefs.subtitleTextSize || 'normal';
    stage.dataset.subWeight = devicePrefs.subtitleTextWeight || 'normal';
    stage.dataset.subFont = devicePrefs.subtitleFontFamily || 'default';
    stage.dataset.subColor = devicePrefs.subtitleTextColor || 'white';
    stage.dataset.subEdge = devicePrefs.subtitleEdgeStyle || 'drop_shadow';
    stage.dataset.subBg = devicePrefs.subtitleBackground || 'semi';
    stage.dataset.subPos = devicePrefs.subtitlePosition || 'bottom';
  }

  function setAccountPreferences(prefs) {
    accountPrefs = normalizePlaybackPreferences(prefs);
    if (!handoffApplied) {
      carriedPrefs = consumeTrackHandoff();
      handoffApplied = true;
    }
    effectivePrefs = mergeSessionPreferences(accountPrefs, carriedPrefs);
    return effectivePrefs;
  }

  function getAccountPrefs() {
    return accountPrefs;
  }

  function getEnginePreferences() {
    return toEnginePreferences(effectivePrefs);
  }

  function getDevicePrefs() {
    return devicePrefs;
  }

  function updateDevicePrefs(patch) {
    devicePrefs = updateDevicePreferences(patch);
    return devicePrefs;
  }

  function resetTrackChoices() {
    manualAudio = false;
    manualSubtitle = false;
  }

  function noteTracksChanged() {
    const state = trackState();
    if (state.selectedSubtitle !== null && state.selectedSubtitle !== undefined) {
      lastSubtitleIndex = Number(state.selectedSubtitle);
    }
    if (trackPicker) trackPicker.refresh();
  }

  function selectedSubtitleTrack() {
    const state = trackState();
    if (state.selectedSubtitle === null || state.selectedSubtitle === undefined) return null;
    const tracks = Array.isArray(state.subtitleTracks) ? state.subtitleTracks : [];
    return tracks.find((track) => track && Number(track.index) === Number(state.selectedSubtitle)) || null;
  }

  function selectedSubtitleIsBurnIn() {
    const track = selectedSubtitleTrack();
    return !!(track && track.requires_burn_in);
  }

  function toggleSubtitles() {
    const player = engine();
    if (!player) return;
    const state = trackState();
    const tracks = Array.isArray(state.subtitleTracks) ? state.subtitleTracks : [];
    const errors = state.subtitleErrors || {};
    // Burn-in (PGS/VobSub) tracks are selectable too; only load errors exclude a track.
    const usable = tracks.filter((track) => track && !errors[String(track.index)]);
    if (!usable.length) {
      osd(t('player.subtitlesUnavailable'));
      return;
    }
    if (state.selectedSubtitle !== null && state.selectedSubtitle !== undefined) {
      manualSubtitle = true;
      player.selectSubtitle(null);
      osd(t('player.subtitlesOff'));
      return;
    }
    // Prefer text/ASS tracks; fall back to burn-in only when no text track is usable.
    const textTracks = usable.filter((track) => !track.requires_burn_in);
    const pool = textTracks.length ? textTracks : usable;
    const remembered = pool.find((entry) => Number(entry.index) === lastSubtitleIndex);
    const preferred = remembered || pool.find((entry) => entry.is_default || entry.is_forced) || pool[0];
    if (preferred && preferred.index !== undefined) {
      manualSubtitle = true;
      player.selectSubtitle(Number(preferred.index));
      osd(t('player.subtitlesOn'));
    }
  }

  function adjustSubtitleOffset(deltaMs) {
    if (selectedSubtitleIsBurnIn()) {
      osd(t('player.subtitleTimingUnavailable'));
      return;
    }
    const raw = Number(deltaMs) || 0;
    const current = Number(devicePrefs.subtitleOffsetMs) || 0;
    const normalized = Math.round(clamp(current + raw, -10_000, 10_000) / 100) * 100;
    if (normalized === current) {
      osd(t('player.subtitleTimingLimit'));
      return;
    }
    updateDevicePrefs({ subtitleOffsetMs: normalized });
    const player = engine();
    if (player) player.setSubtitleOffset(normalized);
    if (normalized === 0) osd(t('player.subtitleTimingReset'));
    else osd(t(normalized > 0 ? 'player.subtitleDelayed' : 'player.subtitleAdvanced', { ms: Math.abs(normalized) }));
  }

  function setSubtitleStyle(style) {
    if (selectedSubtitleIsBurnIn()) {
      osd(t('player.captionStyleUnavailable'));
      return;
    }
    const next = SUBTITLE_STYLES.some((option) => option.value === style) ? style : 'system';
    if (next === devicePrefs.subtitleStyle) return;
    updateDevicePrefs({ subtitleStyle: next });
    applySubtitleStyle();
    const label = SUBTITLE_STYLES.find((option) => option.value === next)?.label || next;
    osd(t('player.captionStyleOsd', { label }));
  }

  function applyQualityCap(cap) {
    const value = QUALITY_OPTIONS.some((option) => option.value === Number(cap)) ? Number(cap) : 0;
    const player = engine();
    if (player && player.getQualityCap() === value) return;
    updateDevicePrefs({ qualityCap: value });
    if (player) player.setQualityCap(value);
    const label = QUALITY_OPTIONS.find((option) => option.value === value)?.label || 'Original';
    osd(t('player.qualityOsd', { label }));
  }

  function stepSpeed(direction) {
    const player = engine();
    const current = player ? Number(player.rate) || 1 : 1;
    let index = PLAYBACK_SPEEDS.indexOf(current);
    if (index < 0) {
      index = direction > 0
        ? PLAYBACK_SPEEDS.findIndex((value) => value > current)
        : PLAYBACK_SPEEDS.length - 1 - [...PLAYBACK_SPEEDS].reverse().findIndex((value) => value < current);
      if (index < 0) index = direction > 0 ? PLAYBACK_SPEEDS.length - 1 : 0;
    } else {
      index = Math.min(PLAYBACK_SPEEDS.length - 1, Math.max(0, index + direction));
    }
    const value = PLAYBACK_SPEEDS[index];
    if (!Number.isFinite(value) || value === current || !player) return;
    player.setRate(value);
    osd(t('player.speedOsd', { rate: `${value}×` }));
  }

  function jumpChapter(direction) {
    const player = engine();
    if (!player) return;
    const chapters = ((detail() && detail().chapters) || [])
      .filter((chapter) => chapter && Number.isFinite(Number(chapter.start_ms)))
      .slice()
      .sort((a, b) => Number(a.start_ms) - Number(b.start_ms));
    if (!chapters.length) {
      void player.seekRelative(direction > 0 ? 30_000 : -30_000, { debounceMs: 220 });
      return;
    }
    const position = player.getPositionMs();
    let target = null;
    if (direction > 0) {
      target = chapters.find((chapter) => Number(chapter.start_ms) > position + 500) || null;
    } else {
      target = chapters.slice().reverse().find((chapter) => Number(chapter.start_ms) < position - 1000) || chapters[0];
    }
    if (!target) return;
    void player.seek(Number(target.start_ms));
    osd(target.title ? t('player.chapterNamed', { title: target.title }) : t('player.chapterNumber', { number: chapters.indexOf(target) + 1 }));
  }

  function goToEpisode(target) {
    if (!target || !target.id) return;
    writeTrackHandoff(composeTrackHandoff({ carried: carriedPrefs, manualAudio, manualSubtitle, trackState: trackState() }));
    const player = engine();
    if (player) {
      try {
        player.prepareExit();
      } catch {
        /* ignore */
      }
    }
    if (typeof navigate === 'function') navigate(`/watch/play/${target.id}`);
  }

  function goToNextEpisode(next) {
    goToEpisode(next);
  }

  function closeExtraDialog() {
    if (!extraDialog) return;
    const dialog = extraDialog;
    extraDialog = null;
    try {
      if (typeof dialog.close === 'function') dialog.close();
    } catch {
      /* ignore */
    }
  }

  function openTrackedDialog(open) {
    closeExtraDialog();
    extraDialog = open();
  }

  function focusMoreAnchor() {
    const anchor = stage && stage.querySelector ? stage.querySelector('#player-more') : null;
    if (!anchor || typeof anchor.focus !== 'function') return;
    try {
      anchor.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }

  function openChapters(fromMenu = false) {
    const data = detail();
    if (!data || !Array.isArray(data.chapters) || !data.chapters.length) return;
    if (fromMenu) focusMoreAnchor();
    openTrackedDialog(() =>
      openChaptersDialog({
        chapters: data.chapters,
        getPositionMs: () => (engine() ? engine().getPositionMs() : 0),
        onSeek: (ms) => {
          const player = engine();
          if (player) void player.seek(ms);
          if (typeof revealControls === 'function') revealControls();
          if (typeof scheduleIdle === 'function') scheduleIdle();
        },
      }),
    );
  }

  function openShortcuts(fromMenu = false) {
    if (fromMenu) focusMoreAnchor();
    openTrackedDialog(() => openShortcutsDialog());
  }

  function openMoreMenu() {
    const data = detail();
    moreMenu = openMoreMenuDialog({
      anchor: stage.querySelector('#player-more'),
      qualityCap: engine() ? engine().getQualityCap() : devicePrefs.qualityCap,
      chapters: (data && data.chapters) || [],
      getPositionMs: () => (engine() ? engine().getPositionMs() : 0),
      onQualitySelect: (cap) => {
        applyQualityCap(cap);
        focusMoreAnchor();
      },
      onSeekChapter: (ms) => {
        const player = engine();
        if (player) void player.seek(ms);
        if (typeof revealControls === 'function') revealControls();
        if (typeof scheduleIdle === 'function') scheduleIdle();
      },
      onShowStats: () => {
        if (typeof setStats === 'function') setStats(true);
      },
      pipSupported: typeof pipSupported === 'function' ? !!pipSupported() : false,
      onTogglePip: () => {
        if (typeof togglePip === 'function') togglePip();
        focusMoreAnchor();
      },
      onOpenChapters: () => openChapters(true),
      onOpenShortcuts: () => openShortcuts(true),
    });
  }

  function refreshTrackPicker() {
    if (trackPicker) trackPicker.refresh();
  }

  function openTrackPickerAction() {
    if (trackPicker) {
      trackPicker.refresh();
      return;
    }
    trackPicker = openTrackPicker({
      getState: () => {
        const state = trackState();
        return {
          audioStreams: state.audioStreams,
          subtitleTracks: state.subtitleTracks,
          subtitleErrors: state.subtitleErrors,
          subtitleLoading: state.subtitleLoading,
          selectedAudio: state.selectedAudio,
          selectedSubtitle: state.selectedSubtitle,
          switching: state.switching,
        };
      },
      getSubtitleSettings: () => ({ offsetMs: devicePrefs.subtitleOffsetMs, style: devicePrefs.subtitleStyle }),
      onSelectAudio: async (index) => {
        manualAudio = true;
        const player = engine();
        if (player) await player.selectAudio(index);
      },
      onSelectSubtitle: (index) => {
        manualSubtitle = true;
        const player = engine();
        if (player) player.selectSubtitle(index);
      },
      onSubtitleOffset: (deltaMs) => adjustSubtitleOffset(deltaMs),
      onSubtitleSync: () => {
        const player = engine();
        if (player && typeof player.syncSubtitles === 'function' && player.syncSubtitles()) {
          osd(t('player.subtitlesSynced'));
        }
      },
      onSubtitleStyle: (style) => setSubtitleStyle(style),
      onClose: () => {
        trackPicker = null;
      },
    });
  }

  function closeOverlays() {
    if (trackPicker) {
      try {
        trackPicker.close();
      } catch {
        /* ignore */
      }
      trackPicker = null;
    }
    if (moreMenu) {
      try {
        moreMenu.close();
      } catch {
        /* ignore */
      }
      moreMenu = null;
    }
    closeExtraDialog();
  }

  function destroy() {
    closeOverlays();
  }

  return {
    applySubtitleStyle,
    setAccountPreferences,
    getAccountPrefs,
    getEnginePreferences,
    getDevicePrefs,
    updateDevicePrefs,
    resetTrackChoices,
    noteTracksChanged,
    toggleSubtitles,
    adjustSubtitleOffset,
    setSubtitleStyle,
    applyQualityCap,
    stepSpeed,
    jumpChapter,
    goToEpisode,
    goToNextEpisode,
    openMoreMenu,
    openShortcuts,
    refreshTrackPicker,
    openTrackPicker: openTrackPickerAction,
    closeOverlays,
    destroy,
  };
}

export default createPlayerActions;
