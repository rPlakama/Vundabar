// Vundabar Web Shell — secondary player menus: the More menu (quality
// ceiling, chapters, stats, PiP, shortcut help), the chapter picker dialog and
// the keyboard-shortcut reference dialog.

import { el, formatDuration, openDialog, openMenu } from '../core/components.js';
import { QUALITY_OPTIONS } from './player_preferences.js';

export const SHORTCUTS = Object.freeze([
  ['Space, K', 'Play or pause'],
  ['J, L or ←, →', 'Seek back or forward 10 seconds'],
  ['Shift + ← / →', 'Seek back or forward 30 seconds'],
  ['Timeline focused: ←, → / ↑, ↓', 'Seek back or forward 5 seconds'],
  ['Timeline focused: Home, End', 'Jump to the start or end'],
  ['↑, ↓', 'Volume up or down 5%'],
  ['M', 'Mute or unmute'],
  ['F', 'Enter or exit fullscreen'],
  ['C', 'Toggle subtitles'],
  ['G, H', 'Subtitle timing earlier or later by 100 ms'],
  ['<, >', 'Playback speed down or up'],
  ['P', 'Picture-in-picture'],
  ['PageUp, PageDown', 'Previous or next chapter'],
  ['0–9', 'Jump to 0%–90% of the title'],
  ['?', 'Show this shortcut list'],
  ['Escape', 'Exit fullscreen, close stats, or leave the player'],
]);

function chapterRows(chapters, currentMs) {
  const rows = [];
  let activeIndex = 0;
  for (let i = 0; i < chapters.length; i += 1) {
    const start = Number(chapters[i].start_ms) || 0;
    if (start <= currentMs) activeIndex = i;
  }
  for (let i = 0; i < chapters.length; i += 1) {
    const chapter = chapters[i];
    const start = Number(chapter.start_ms) || 0;
    rows.push({ chapter, start, active: i === activeIndex });
  }
  return rows;
}

export function openChaptersDialog({ chapters, getPositionMs, onSeek }) {
  const list = el('div', { class: 'player-chapter-list', role: 'group', 'aria-label': 'Chapters' });
  const items = Array.isArray(chapters) ? chapters.filter((chapter) => chapter && Number.isFinite(Number(chapter.start_ms))) : [];
  const body = el('div', { class: 'player-chapter-dialog' }, list);
  let dialogApi = null;
  if (!items.length) {
    list.append(el('p', { class: 'muted' }, 'No chapters were reported for this title.'));
  } else {
    const current = typeof getPositionMs === 'function' ? Number(getPositionMs()) || 0 : 0;
    for (const row of chapterRows(items, current)) {
      const label = row.chapter.title ? String(row.chapter.title) : `Chapter ${items.indexOf(row.chapter) + 1}`;
      const btn = el(
        'button',
        {
          type: 'button',
          class: `player-chapter-option${row.active ? ' is-current' : ''}`,
          'aria-current': row.active ? 'true' : undefined,
          onClick: () => {
            if (typeof onSeek === 'function') onSeek(row.start);
            if (dialogApi && typeof dialogApi.close === 'function') dialogApi.close();
          },
        },
        el('span', { class: 'player-chapter-time' }, formatDuration(row.start)),
        el('span', { class: 'player-chapter-title' }, label),
      );
      list.append(btn);
    }
  }
  dialogApi = openDialog({
    id: 'player-chapters-dialog',
    title: 'Chapters',
    size: 'medium',
    body,
    actions: [{ id: 'player-chapters-close', label: 'Close', variant: 'text' }],
  });
  return dialogApi;
}

export function openShortcutsDialog() {
  const list = el('dl', { class: 'player-shortcut-list' });
  for (const [keys, description] of SHORTCUTS) {
    list.append(
      el('dt', { class: 'player-shortcut-keys' }, ...keys.split(', ').flatMap((part, index) => [index ? ' / ' : null, el('kbd', {}, part)])),
      el('dd', { class: 'player-shortcut-desc' }, description),
    );
  }
  return openDialog({
    id: 'player-shortcuts-dialog',
    title: 'Keyboard shortcuts',
    size: 'medium',
    body: list,
    actions: [{ id: 'player-shortcuts-close', label: 'Close', variant: 'text' }],
  });
}

export function openMoreMenu({
  anchor,
  qualityCap = 0,
  chapters = [],
  getPositionMs,
  onQualitySelect,
  onSeekChapter,
  onShowStats,
  pipSupported = false,
  onTogglePip,
  onOpenChapters,
  onOpenShortcuts,
} = {}) {
  const chapterItems = Array.isArray(chapters) ? chapters : [];
  const items = [{ heading: true, label: 'Quality' }];
  for (const option of QUALITY_OPTIONS) {
    items.push({
      label: option.label,
      icon: Number(qualityCap) === option.value ? 'check' : undefined,
      id: `player-quality-${option.value || 'original'}`,
      onSelect: () => {
        if (typeof onQualitySelect === 'function') onQualitySelect(option.value);
      },
    });
  }
  items.push(
    { separator: true },
    {
      label: 'Chapters',
      icon: 'list',
      id: 'player-menu-chapters',
      disabled: chapterItems.length === 0,
      onSelect: () => {
        if (typeof onOpenChapters === 'function') onOpenChapters();
        else openChaptersDialog({ chapters: chapterItems, getPositionMs, onSeek: onSeekChapter });
      },
    },
    {
      label: 'Stats for nerds',
      icon: 'info',
      id: 'player-menu-stats',
      onSelect: () => {
        if (typeof onShowStats === 'function') onShowStats();
      },
    },
    {
      label: 'Picture in picture',
      icon: 'pip',
      id: 'player-menu-pip',
      disabled: !pipSupported,
      onSelect: () => {
        if (typeof onTogglePip === 'function') onTogglePip();
      },
    },
    {
      label: 'Keyboard shortcuts',
      icon: 'help',
      id: 'player-menu-shortcuts',
      onSelect: () => {
        if (typeof onOpenShortcuts === 'function') onOpenShortcuts();
        else openShortcutsDialog();
      },
    },
  );
  return openMenu(anchor, items, { align: 'end', label: 'Playback options' });
}

export default openMoreMenu;
