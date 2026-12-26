// Vundabar Read Space — shared Mark as Read / Mark as Unread / Mark read up to
// chapter & bounded bulk series helpers (Luthesca-parity reading progress ops).

import * as read from './api_read.js';

export const READ_COMPLETE_THRESHOLD_PCT = 99.5;

/** True when a work card/detail is considered fully read. */
export function isWorkRead(work) {
  if (!work) return false;
  const pct = Number(work.progress_pct);
  if (Number.isFinite(pct) && pct >= READ_COMPLETE_THRESHOLD_PCT) return true;
  const raw = work.progress && Number(work.progress.pct);
  if (Number.isFinite(raw)) return raw >= (raw <= 1 ? 0.995 : READ_COMPLETE_THRESHOLD_PCT);
  return false;
}

/** True when a chapter index has been completed under the work's progress. */
export function isChapterRead(work, chapterIdx) {
  if (isWorkRead(work)) return true;
  const current = work && work.progress ? Number(work.progress.chapter_idx) : -1;
  return Number.isFinite(current) && current > chapterIdx;
}

/** Build the completion progress payload for a fixed-page or reflowable work. */
export function markReadPayload(work) {
  const fixed = read.isFixedPageKind(work);
  const lastChapter = Math.max(0, (Number(work && work.chapter_count) || 1) - 1);
  const lastPage = Math.max(0, (Number(work && work.page_count) || 1) - 1);
  return {
    chapter_idx: fixed ? 0 : lastChapter,
    page_idx: fixed ? lastPage : 0,
    block_idx: 0,
    char_offset: 0,
    pct: 1,
  };
}

/** Mark one work fully read (`pct = 1.0`). */
export async function markWorkRead(work) {
  const dto = await read.updateProgress(work.id, markReadPayload(work));
  work.progress = dto;
  work.progress_pct = 100;
  return dto;
}

/** Clear one work's reading progress (`DELETE /read/works/:id/progress`). */
export async function markWorkUnread(work) {
  await read.clearProgress(work.id);
  work.progress = null;
  work.progress_pct = 0;
}

/**
 * Mark every chapter up to and including `chapterIdx` as read.
 * Completing the final chapter marks the whole work read (`pct = 1.0`);
 * earlier chapters advance resume position to `chapterIdx + 1`.
 */
export async function markReadUpToChapter(work, chapterIdx, totalChapters) {
  const total = Math.max(1, Number(totalChapters) || Number(work && work.chapter_count) || 1);
  const idx = Math.max(0, Math.min(total - 1, Number(chapterIdx) || 0));
  if (idx >= total - 1) return markWorkRead(work);
  const nextIdx = idx + 1;
  const pct = Math.min(0.99, nextIdx / total);
  const dto = await read.updateProgress(work.id, {
    chapter_idx: nextIdx,
    block_idx: 0,
    char_offset: 0,
    page_idx: 0,
    pct,
  });
  work.progress = dto;
  work.progress_pct = Math.round(pct * 1000) / 10;
  return dto;
}

/**
 * Bulk mark a list of works read or unread in bounded parallel batches (max 6
 * concurrent requests so HTTP/1.1 connection pools are never saturated).
 */
export async function bulkMarkWorks(works, markRead, { batchSize = 6, isDisposed } = {}) {
  const list = (Array.isArray(works) ? works : []).filter((w) => w && w.id !== undefined && w.id !== null);
  let succeeded = 0;
  let failed = 0;
  for (let i = 0; i < list.length; i += batchSize) {
    const chunk = list.slice(i, i + batchSize);
    const results = await Promise.allSettled(
      chunk.map((work) => (markRead ? markWorkRead(work) : markWorkUnread(work))),
    );
    for (const res of results) {
      if (res.status === 'fulfilled') succeeded += 1;
      else failed += 1;
    }
    if (typeof isDisposed === 'function' && isDisposed()) break;
  }
  return { total: list.length, succeeded, failed };
}
