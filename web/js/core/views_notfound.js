// Vundabar — not-found view for unknown routes (fallback route `*`).
// Renders one h1 inside <main>, helpful copy and recovery actions.
import { el, icon, linkButton, button } from './components.js';

export async function mount(root, ctx) {
  ctx.setTitle('Page not found');
  const actions = el('div', { class: 'cluster' },
    linkButton({ href: '/watch/home', label: 'Go to Watch home', icon: 'watch', variant: 'filled' }),
    linkButton({ href: '/read/home', label: 'Go to Read home', icon: 'read', variant: 'tonal' }),
    button({ label: 'Retry', icon: 'refresh', variant: 'outlined', onClick: () => ctx.rerender() }),
  );
  const page = el('div', { class: 'page not-found-page' },
    el('div', { class: 'page-header' },
      el('div', { class: 'page-header-main' },
        el('h1', { class: 'page-title' }, 'Page not found'),
        el('p', { class: 'page-subtitle' }, 'The page you are looking for does not exist, or it may have moved. Check the address or head back to your library.'),
      ),
    ),
    el('div', { class: 'empty-state', role: 'status' },
      el('span', { class: 'empty-state-icon', 'aria-hidden': 'true' }, icon('search', { size: 28 })),
      el('p', { class: 'empty-state-message' }, 'You can return to the Watch or Read home, or open the navigation to pick another destination.'),
      actions,
    ),
  );
  root.appendChild(page);
}
