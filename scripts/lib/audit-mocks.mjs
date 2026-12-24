// Vundabar visual audit — loopback mock providers (AO3 + translation).
//
// QA-owned, zero dependencies. The shapes match docs/impl-contract.md §3 and
// the read-catalog AO3/translation clients:
//   * AO3: `GET /works/search?work_search[query]=...` result list with
//     `li.work-<id>`, `h4.heading a`, `h5.fandoms a.tag`, `ul.tags li a.tag`,
//     `blockquote.userstuff`; `GET /works/<id>` with `h2.title`, `a[rel=author]`,
//     tags + summary + chapter links `/works/<id>/chapters/<n>`; chapter pages
//     with `#chapters .userstuff`.
//   * Translation: OpenAI-compatible `POST /chat/completions` returning a
//     deterministic `[translated] ...` HTML paragraph, and LibreTranslate
//     `POST /translate` returning `{translatedText: "[translated] ..."}`.

import { createServer } from 'node:http';

const AO3_WORKS = {
  12345: {
    title: 'Mock AO3 Work',
    author: 'mockauthor',
    fandom: 'Mock Fandom',
    summary: 'A deterministic mock work used by the Vundabar visual audit.',
    tags: ['Fluff', 'Test'],
    words: 42,
    kudos: 7,
    chapters: [
      {
        n: 1,
        title: 'Chapter 1: Mock Beginning',
        paras: [
          'Mock chapter one begins in a quiet archive beside the sea.',
          'A second paragraph keeps the chapter comfortably readable for the audit.',
        ],
      },
      {
        n: 2,
        title: 'Chapter 2: Mock End',
        paras: [
          'Mock chapter two closes the archive and everyone goes home.',
          'The final paragraph is short, calm and completely deterministic.',
        ],
      },
    ],
  },
  67890: {
    title: 'Second Mock Work',
    author: 'secondauthor',
    fandom: 'Mock Fandom',
    summary: 'A second deterministic mock work for search result coverage.',
    tags: ['Adventure', 'Test'],
    words: 30,
    kudos: 3,
    chapters: [
      {
        n: 1,
        title: 'Chapter 1: Second Start',
        paras: ['A second mock work begins with a short deterministic paragraph.'],
      },
    ],
  },
};

const esc = (value) =>
  String(value)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');

function ao3SearchItem(id) {
  const work = AO3_WORKS[id];
  return `<li class="work-${id} work blurb group" id="work_${id}" role="article">
  <div class="header module">
    <h4 class="heading"><a href="/works/${id}">${esc(work.title)}</a></h4>
    <h5 class="byline heading"><a rel="author" href="/users/${esc(work.author)}">${esc(work.author)}</a></h5>
    <h5 class="fandoms heading"><a class="tag" href="/tags/${encodeURIComponent(work.fandom)}">${esc(work.fandom)}</a></h5>
  </div>
  <h6 class="landmark heading">Tags</h6>
  <ul class="tags commastags">
    <li class="warnings"><a class="tag" href="/tags/No%20Archive%20Warnings%20Apply">No Archive Warnings Apply</a></li>
    <li class="relationships"><a class="tag" href="/tags/Mock%20Pairing">Mock Pairing</a></li>
    <li class="characters"><a class="tag" href="/tags/Mock%20Character">Mock Character</a></li>
    ${work.tags.map((tag) => `<li class="freeforms"><a class="tag" href="/tags/${encodeURIComponent(tag)}">${esc(tag)}</a></li>`).join('\n    ')}
  </ul>
  <blockquote class="userstuff summary"><p>${esc(work.summary)}</p></blockquote>
  <dl class="stats">
    <dt class="language">Language:</dt><dd class="language">English</dd>
    <dt class="words">Words:</dt><dd class="words">${work.words}</dd>
    <dt class="chapters">Chapters:</dt><dd class="chapters">${work.chapters.length}/${work.chapters.length}</dd>
    <dt class="kudos">Kudos:</dt><dd class="kudos">${work.kudos}</dd>
    <dt class="status">Updated:</dt><dd class="status">2024-01-01</dd>
  </dl>
</li>`;
}

function ao3SearchPage(ids) {
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Mock AO3 Search</title></head>
<body><div id="main"><h2 class="heading">Search Results</h2>
<ol class="work index group">
${ids.map(ao3SearchItem).join('\n')}
</ol>
</div></body></html>`;
}

function ao3WorkPage(id) {
  const work = AO3_WORKS[id];
  const chapterLinks = work.chapters
    .map((ch) => `<li><a href="/works/${id}/chapters/${ch.n}">${ch.n}. ${esc(ch.title)}</a></li>`)
    .join('\n      ');
  const first = work.chapters[0];
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>${esc(work.title)} - Mock AO3</title></head>
<body><div id="workskin">
  <div class="preface group">
    <h2 class="title heading"><a href="/works/${id}">${esc(work.title)}</a></h2>
    <h3 class="byline heading"><a rel="author" href="/users/${esc(work.author)}">${esc(work.author)}</a></h3>
    <dl class="stats">
      <dt class="rating">Rating:</dt><dd class="rating"><a class="tag" href="/tags/General%20Audiences">General Audiences</a></dd>
      <dt class="warnings">Warnings:</dt><dd class="warning"><a class="tag" href="/tags/No%20Archive%20Warnings%20Apply">No Archive Warnings Apply</a></dd>
      <dt class="category">Category:</dt><dd class="category"><a class="tag" href="/tags/Gen">Gen</a></dd>
      <dt class="fandom">Fandom:</dt><dd class="fandom"><a class="tag" href="/tags/${encodeURIComponent(work.fandom)}">${esc(work.fandom)}</a></dd>
      <dt class="relationship">Relationship:</dt><dd class="relationship"><a class="tag" href="/tags/Mock%20Pairing">Mock Pairing</a></dd>
      <dt class="character">Character:</dt><dd class="character"><a class="tag" href="/tags/Mock%20Character">Mock Character</a></dd>
      <dt class="freeform">Additional Tags:</dt><dd class="freeform">${work.tags.map((t) => `<a class="tag" href="/tags/${encodeURIComponent(t)}">${esc(t)}</a>`).join(', ')}</dd>
      <dt class="language">Language:</dt><dd class="language">English</dd>
      <dt class="words">Words:</dt><dd class="words">${work.words}</dd>
      <dt class="chapters">Chapters:</dt><dd class="chapters">${work.chapters.length}/${work.chapters.length}</dd>
      <dt class="kudos">Kudos:</dt><dd class="kudos">${work.kudos}</dd>
      <dt class="status">Updated:</dt><dd class="status">2024-01-01</dd>
    </dl>
    <div id="summary" class="summary module">
      <h3 class="heading">Summary:</h3>
      <blockquote class="userstuff"><p>${esc(work.summary)}</p></blockquote>
    </div>
  </div>
  <div id="chapters" role="article">
    <div class="chapter" role="article">
      <div class="chapter-header"><h3 class="title">${esc(first.title)}</h3></div>
      <div class="userstuff">${first.paras.map((p) => `<p>${esc(p)}</p>`).join('')}</div>
    </div>
  </div>
  <ol class="chapter index group">
      ${chapterLinks}
  </ol>
</div></body></html>`;
}

function ao3ChapterPage(id, chapterRef) {
  const work = AO3_WORKS[id];
  const chapter = work.chapters.find((ch) => String(ch.n) === String(chapterRef)) || work.chapters[0];
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>${esc(chapter.title)} - ${esc(work.title)} - Mock AO3</title></head>
<body><div id="workskin"><div id="chapters" role="article">
  <div class="chapter" role="article">
    <div class="chapter-header"><h3 class="title">${esc(chapter.title)}</h3></div>
    <div class="userstuff">${chapter.paras.map((p) => `<p>${esc(p)}</p>`).join('')}</div>
  </div>
</div></div></body></html>`;
}

function sendJson(response, status, value) {
  const body = JSON.stringify(value);
  response.writeHead(status, { 'content-type': 'application/json; charset=utf-8', 'content-length': Buffer.byteLength(body) });
  response.end(body);
}

function readBody(request) {
  return new Promise((resolveRead) => {
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => resolveRead(Buffer.concat(chunks).toString('utf8')));
  });
}

/** Start the AO3 mock on a random loopback port. */
export async function startAo3Mock() {
  const requests = [];
  const server = createServer(async (request, response) => {
    const url = new URL(request.url || '/', 'http://127.0.0.1');
    requests.push({ method: request.method, path: url.pathname, query: url.search });
    if (request.method !== 'GET' && request.method !== 'HEAD') {
      response.writeHead(405, { 'content-type': 'text/plain' });
      response.end('method not allowed');
      return;
    }
    try {
      if (url.pathname === '/works/search' || url.pathname === '/works') {
        const q = (url.searchParams.get('work_search[query]') || url.searchParams.get('q') || '').trim();
        // "Mock" (or an empty query) returns both mock works; any other query
        // returns an empty result list so empty states can be exercised.
        const ids = !q || /mock/i.test(q) ? Object.keys(AO3_WORKS) : [];
        const html = ao3SearchPage(ids);
        response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
        response.end(html);
        return;
      }
      const chapterMatch = url.pathname.match(/^\/works\/(\d+)\/chapters\/(\d+)\/?$/);
      if (chapterMatch && AO3_WORKS[chapterMatch[1]]) {
        const html = ao3ChapterPage(chapterMatch[1], chapterMatch[2]);
        response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
        response.end(html);
        return;
      }
      const workMatch = url.pathname.match(/^\/works\/(\d+)\/?$/);
      if (workMatch && AO3_WORKS[workMatch[1]]) {
        const html = ao3WorkPage(workMatch[1]);
        response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
        response.end(html);
        return;
      }
      response.writeHead(404, { 'content-type': 'text/html; charset=utf-8' });
      response.end('<!doctype html><html><body><h1>Not found</h1></body></html>');
    } catch (error) {
      response.writeHead(500, { 'content-type': 'text/plain' });
      response.end(`mock error: ${error.message}`);
    }
  });
  await new Promise((resolveListen, rejectListen) => {
    server.once('error', rejectListen);
    server.listen(0, '127.0.0.1', resolveListen);
  });
  const { port } = server.address();
  return {
    kind: 'ao3',
    url: `http://127.0.0.1:${port}`,
    requests,
    stop: () => new Promise((resolveStop) => {
      server.close(() => resolveStop());
      server.closeAllConnections?.();
    }),
  };
}

/** Start the translation mock (OpenAI-compatible + LibreTranslate). */
export async function startTranslationMock() {
  const requests = [];
  const server = createServer(async (request, response) => {
    const url = new URL(request.url || '/', 'http://127.0.0.1');
    requests.push({ method: request.method, path: url.pathname });
    if (request.method !== 'POST') {
      response.writeHead(405, { 'content-type': 'application/json' });
      response.end(JSON.stringify({ error: 'method not allowed' }));
      return;
    }
    let body = {};
    try {
      const raw = await readBody(request);
      body = raw ? JSON.parse(raw) : {};
    } catch {
      body = {};
    }
    try {
      if (url.pathname.endsWith('/chat/completions')) {
        const messages = Array.isArray(body.messages) ? body.messages : [];
        const lastUser = [...messages].reverse().find((m) => m && m.role === 'user');
        const text = typeof lastUser?.content === 'string' ? lastUser.content : '';
        const chars = text.length;
        const content = `<p>[translated] Mock translated chapter text (${chars} chars).</p>`;
        sendJson(response, 200, {
          id: 'chatcmpl-mock-audit',
          object: 'chat.completion',
          created: 1704067200,
          model: typeof body.model === 'string' ? body.model : 'mock',
          choices: [{ index: 0, message: { role: 'assistant', content }, finish_reason: 'stop' }],
          usage: { prompt_tokens: chars, completion_tokens: content.length, total_tokens: chars + content.length },
        });
        return;
      }
      if (url.pathname.endsWith('/translate')) {
        const q = typeof body.q === 'string' ? body.q : '';
        sendJson(response, 200, {
          translatedText: `[translated] ${q}`,
          detectedLanguage: { confidence: 100, language: 'en' },
        });
        return;
      }
      sendJson(response, 404, { error: { message: `unknown mock path ${url.pathname}` } });
    } catch (error) {
      sendJson(response, 500, { error: { message: `mock error: ${error.message}` } });
    }
  });
  await new Promise((resolveListen, rejectListen) => {
    server.once('error', rejectListen);
    server.listen(0, '127.0.0.1', resolveListen);
  });
  const { port } = server.address();
  return {
    kind: 'translation',
    url: `http://127.0.0.1:${port}`,
    requests,
    stop: () => new Promise((resolveStop) => {
      server.close(() => resolveStop());
      server.closeAllConnections?.();
    }),
  };
}

/** Start both mocks; returns handles + one `stop()`. */
export async function startMocks(log) {
  const ao3 = await startAo3Mock();
  const translation = await startTranslationMock();
  log?.info(`mocks: AO3 ${ao3.url} · translation ${translation.url}`);
  return {
    ao3,
    translation,
    requests: { ao3: ao3.requests, translation: translation.requests },
    async stop() {
      await Promise.all([ao3.stop(), translation.stop()]);
    },
  };
}
