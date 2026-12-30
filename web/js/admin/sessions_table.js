// Shared active-sessions table + confirm/revoke helper used by Admin Overview
// and Admin Users & ACLs tabs.

import { confirmDialog, el } from '../core/components.js';
import { adminButton, badge, deviceLabel, fmtDateTime } from './admin_ui.js';
import { errorMessage, revokeSession } from './api_admin.js';

/** Build the `#admin-sessions` table (with optional Revoke buttons). */
export function buildSessionsTable({
  sessions = [],
  busyIds = new Set(),
  idPrefix = 'admin',
  caption = 'Active sessions and devices',
  currentLabel = 'Current',
  onRevoke,
} = {}) {
  const rows = sessions.length
    ? sessions.map((session) => {
      const isCurrent = Boolean(session.current);
      const ua = session.user_agent || '';
      const device = deviceLabel(ua);
      return el('tr', { dataset: { sessionId: String(session.id), current: isCurrent ? 'true' : 'false' } },
        el('td', { class: 'admin-cell-user' }, el('span', { class: 'admin-strong' }, session.username || '—')),
        el('td', { class: 'admin-cell-device' },
          el('span', { class: 'admin-device', title: ua || 'No user agent recorded' }, device)),
        el('td', { class: 'admin-cell-when' }, fmtDateTime(session.created_at)),
        el('td', { class: 'admin-cell-when' }, session.last_seen_at ? fmtDateTime(session.last_seen_at) : '—'),
        el('td', { class: 'admin-cell-status' },
          isCurrent ? badge(currentLabel, 'primary') : badge('Active', 'neutral')),
        el('td', { class: 'admin-cell-actions' },
          adminButton({
            id: `${idPrefix}-session-revoke-${session.id}`,
            action: 'revoke-session',
            label: 'Revoke',
            iconName: 'logout',
            variant: 'outlined',
            className: 'admin-btn-danger',
            disabled: busyIds.has(session.id),
            dataset: { sessionId: String(session.id) },
            ariaLabel: `Revoke session for ${session.username || 'account'} on ${device}`,
            onClick: () => {
              if (typeof onRevoke === 'function') void onRevoke(session);
            },
          })));
    })
    : [el('tr', { class: 'admin-empty-row' },
      el('td', { colspan: '6' }, el('p', { class: 'admin-inline-empty muted' }, 'No active sessions.')))];

  return el('div', { class: 'table-wrap' },
    el('table', { class: 'data-table admin-table admin-sessions-table', id: 'admin-sessions' },
      el('caption', { class: 'visually-hidden' }, caption),
      el('thead', {},
        el('tr', {},
          el('th', { scope: 'col' }, 'User'),
          el('th', { scope: 'col' }, 'Device'),
          el('th', { scope: 'col' }, 'Signed in'),
          el('th', { scope: 'col' }, 'Last seen'),
          el('th', { scope: 'col' }, 'Status'),
          el('th', { scope: 'col' }, 'Actions'))),
      el('tbody', {}, ...rows)));
}

/**
 * Confirm and revoke a session row while guarding concurrent clicks and
 * disposal. Delegates state updates/rendering to caller callbacks.
 */
export async function confirmAndRevokeSession({
  session,
  busyIds,
  isDisposed = () => false,
  includeCurrentWarning = false,
  onBefore,
  onSuccess,
  onError,
} = {}) {
  if (!session || busyIds.has(session.id)) return;
  const isCurrent = Boolean(session.current);
  const ok = await confirmDialog({
    title: 'Revoke session?',
    message: includeCurrentWarning && isCurrent
      ? 'This is your current session. Revoking it signs you out immediately and you will need to sign in again.'
      : `${session.username || 'This account'} will be signed out on ${deviceLabel(session.user_agent)}.`,
    confirmLabel: 'Revoke session',
    cancelLabel: 'Cancel',
    danger: true,
  });
  if (!ok || isDisposed()) return;
  busyIds.add(session.id);
  if (typeof onBefore === 'function') onBefore();
  try {
    await revokeSession(session.id);
    if (isDisposed()) return;
    busyIds.delete(session.id);
    if (typeof onSuccess === 'function') await onSuccess(session);
  } catch (err) {
    if (isDisposed()) return;
    busyIds.delete(session.id);
    if (typeof onError === 'function') onError(errorMessage(err, 'Could not revoke the session.'));
  }
}
