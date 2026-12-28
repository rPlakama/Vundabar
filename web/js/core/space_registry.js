// Vundabar — space registry: typed media spaces (Watch | Read), their global
// navigation destinations and the complete route table (web-contract §3).
// Adding a future `listen` space means adding a descriptor + nav list here.

/** Space descriptors. `rootRoute` is the space home; `searchRoute` drives the app-bar search. */
export const SPACES = [
  {
    id: 'watch',
    label: 'Watch',
    icon: 'watch',
    rootRoute: '/watch/home',
    searchRoute: '/watch/search',
    searchEndpoint: '/api/v1/search?space=watch',
    kind: 'video',
  },
  {
    id: 'read',
    label: 'Read',
    icon: 'read',
    rootRoute: '/read/home',
    searchRoute: '/read/search',
    searchEndpoint: '/api/v1/search?space=read',
    kind: 'text',
  },
];

function dest(id, label, icon, href, scope = 'core', space = null) {
  return { id, label, icon, href, scope, space };
}

/** Global destinations rendered in identical order across drawer / rail / bottom bar. */
export const SPACE_NAV = {
  watch: [
    dest('home', 'Home', 'home', '/watch/home', 'core', 'watch'),
    dest('libraries', 'Libraries', 'library', '/watch/libraries', 'core', 'watch'),
    dest('collections', 'Collections', 'collections', '/watch/collections', 'core', 'watch'),
    dest('likes', 'Likes', 'likes', '/watch/likes', 'core', 'watch'),
    dest('history', 'History', 'history', '/watch/history', 'core', 'watch'),
  ],
  read: [
    dest('home', 'Home', 'home', '/read/home', 'core', 'read'),
    dest('libraries', 'Libraries', 'library', '/read/libraries', 'core', 'read'),
    dest('collections', 'Collections', 'collections', '/read/collections', 'core', 'read'),
    dest('likes', 'Likes', 'likes', '/read/likes', 'core', 'read'),
    dest('history', 'History', 'history', '/read/history', 'core', 'read'),
    dest('ao3', 'AO3', 'ao3', '/read/ao3', 'extended', 'read'),
    dest('translations', 'Translations', 'translate', '/read/translations', 'extended', 'read'),
  ],
};

/** Look up a space descriptor by id (`watch` | `read`). */
export function getSpace(id) {
  return SPACES.find((space) => space.id === id) || null;
}

function cleanPath(path) {
  let value = String(path || '/');
  const queryIndex = value.search(/[?#]/);
  if (queryIndex >= 0) value = value.slice(0, queryIndex);
  if (!value.startsWith('/')) value = `/${value}`;
  if (value.length > 1) value = value.replace(/\/+$/, '');
  return value || '/';
}

/**
 * Space owning a pathname: `'watch' | 'read' | 'admin' | null`.
 * `/admin/*` is its own isolated space (never a Watch/Read destination).
 */
export function activeSpaceForPath(path) {
  const pathname = cleanPath(path);
  if (pathname === '/watch' || pathname.startsWith('/watch/')) return 'watch';
  if (pathname === '/read' || pathname.startsWith('/read/')) return 'read';
  if (pathname === '/admin' || pathname.startsWith('/admin/')) return 'admin';
  return null;
}

const NAV_MATCHERS = {
  home: (p, root) => p === `${root}/home`,
  libraries: (p, root) => p === `${root}/libraries` || p === `${root}/library` || p.startsWith(`${root}/library/`),
  collections: (p, root) => p === `${root}/collections` || p.startsWith(`${root}/collections/`),
  likes: (p, root) => p === `${root}/likes`,
  history: (p, root) => p === `${root}/history`,
  ao3: (p, root) => p === `${root}/ao3` || p.startsWith(`${root}/ao3/`),
  translations: (p, root) => p === `${root}/translations`,
};

/**
 * Active destination id for a path within a space (`home | libraries |
 * collections | likes | history | ao3 | translations`), or null.
 */
export function activeNavForPath(path, space) {
  if (space !== 'watch' && space !== 'read') return null;
  const pathname = cleanPath(path);
  const root = `/${space}`;
  for (const item of SPACE_NAV[space] || []) {
    const matcher = NAV_MATCHERS[item.id];
    if (matcher && matcher(pathname, root)) return item.id;
  }
  return null;
}

/* ------------------------------------------------------------------ */
/* Route table                                                         */
/* ------------------------------------------------------------------ */
const ASSET_REV =
  (typeof document !== 'undefined' &&
    document.querySelector('meta[name="vundabar-rev"]')?.getAttribute('content')) ||
  '';
const REV_Q = ASSET_REV ? `?v=${encodeURIComponent(ASSET_REV)}` : '';
const loadWatch = (file, exportName = 'mount') => () => import(`/js/spaces/watch/${file}${REV_Q}`).then((mod) => mod[exportName]);
const loadRead = (file, exportName = 'mount') => () => import(`/js/spaces/read/${file}${REV_Q}`).then((mod) => mod[exportName]);
const loadAdmin = () => import(`/js/admin/admin_shell.js${REV_Q}`).then((mod) => mod.mountAdmin);
const loadAuth = (exportName) => () => import(`/js/core/views_auth.js${REV_Q}`).then((mod) => mod[exportName]);
const loadSettings = (exportName) => () => import(`/js/core/views_settings.js${REV_Q}`).then((mod) => mod[exportName]);
const loadSearch = () => () => import(`/js/core/views_search.js${REV_Q}`).then((mod) => mod.mount);

/**
 * Route descriptors: `{ path, load?, redirect?, space?, immersive?, public?, admin? }`.
 * Dynamic imports resolve the named `mount` exports from contract §3.
 * `/` and `/admin` are redirects; the `*` fallback renders the not-found view.
 */
export const routes = [
  {
    path: '/',
    redirect: ({ auth }) => {
      if (auth && auth.needs_setup) return '/setup';
      if (auth && auth.authenticated) return '/watch/home';
      return '/login';
    },
  },
  { path: '/setup', load: loadAuth('mountSetup'), public: true },
  { path: '/login', load: loadAuth('mountLogin'), public: true },

  // Watch space
  { path: '/watch/home', load: loadWatch('home.js'), space: 'watch' },
  { path: '/watch/libraries', load: loadWatch('library.js', 'mountIndex'), space: 'watch' },
  { path: '/watch/library/:id', load: loadWatch('library.js'), space: 'watch' },
  { path: '/watch/item/:id', load: loadWatch('detail.js'), space: 'watch' },
  { path: '/watch/series/:id', load: loadWatch('series.js'), space: 'watch' },
  { path: '/watch/search', load: loadSearch(), space: 'watch' },
  { path: '/watch/collections', load: loadWatch('lists.js', 'mountCollections'), space: 'watch' },
  { path: '/watch/collections/:id', load: loadWatch('lists.js', 'mountCollections'), space: 'watch' },
  { path: '/watch/likes', load: loadWatch('lists.js', 'mountLikes'), space: 'watch' },
  { path: '/watch/history', load: loadWatch('lists.js', 'mountHistory'), space: 'watch' },
  { path: '/watch/play/:id', load: () => import(`/js/player/player_view.js${REV_Q}`).then((mod) => mod.mount), space: 'watch', immersive: true },

  // Read space
  { path: '/read/home', load: loadRead('home.js'), space: 'read' },
  { path: '/read/libraries', load: loadRead('library.js', 'mountIndex'), space: 'read' },
  { path: '/read/library/:id', load: loadRead('library.js'), space: 'read' },
  { path: '/read/work/:id', load: loadRead('detail.js'), space: 'read' },
  { path: '/read/series/:id', load: loadRead('series.js'), space: 'read' },
  { path: '/read/search', load: loadSearch(), space: 'read' },
  { path: '/read/collections', load: loadRead('lists.js', 'mountCollections'), space: 'read' },
  { path: '/read/collections/:id', load: loadRead('lists.js', 'mountCollections'), space: 'read' },
  { path: '/read/likes', load: loadRead('lists.js', 'mountLikes'), space: 'read' },
  { path: '/read/history', load: loadRead('lists.js', 'mountHistory'), space: 'read' },
  { path: '/read/ao3', load: loadRead('ao3_hub.js'), space: 'read' },
  { path: '/read/ao3/tag', load: loadRead('ao3_tag_view.js'), space: 'read' },
  { path: '/read/ao3/tag/:tag', load: loadRead('ao3_tag_view.js'), space: 'read' },
  { path: '/read/ao3/work/:id', load: () => import(`/js/spaces/read/ao3_hub.js${REV_Q}`).then((mod) => mod.mountWork || mod.mount), space: 'read' },
  { path: '/read/translations', load: loadRead('translations.js'), space: 'read' },
  { path: '/read/open/:id', load: () => import(`/js/readers/reader_host.js${REV_Q}`).then((mod) => mod.mount), space: 'read', immersive: true },

  // Universal search & shared account/settings (protected)
  { path: '/search', load: loadSearch() },
  { path: '/settings', load: loadSettings('mountSettings') },
  { path: '/settings/api-keys', load: loadSettings('mountApiKeys') },
  { path: '/account', load: loadSettings('mountAccount') },

  // Separated Admin Dashboard (admin role only; global shell chrome stays visible)
  { path: '/admin', redirect: '/admin/overview', space: 'admin' },
  { path: '/admin/overview', load: loadAdmin, space: 'admin', admin: true },
  { path: '/admin/libraries', load: loadAdmin, space: 'admin', admin: true },
  { path: '/admin/users', load: loadAdmin, space: 'admin', admin: true },
  { path: '/admin/tasks', load: loadAdmin, space: 'admin', admin: true },
  { path: '/admin/activity', load: loadAdmin, space: 'admin', admin: true },
  { path: '/admin/settings', load: loadAdmin, space: 'admin', admin: true },

  // Fallback (unknown path) — not-found view with links home (inside <main>).
  { path: '*', load: () => import(`/js/core/views_notfound.js${REV_Q}`).then((mod) => mod.mount), public: true, fallback: true },
];

export default { SPACES, SPACE_NAV, getSpace, activeSpaceForPath, activeNavForPath, routes };
