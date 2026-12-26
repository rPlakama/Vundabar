// Node tests for `web/js/player/subtitle_fetch.js`: retry/abort matrix, WebVTT
// parsing (BOM/CRLF/header/NOTE/STYLE/REGION/cue ids/settings/timestamps) and
// cue-offset helpers.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  RETRYABLE_STATUSES,
  SUBTITLE_FETCH_ATTEMPTS,
  SUBTITLE_FETCH_BASE_DELAY_MS,
  SubtitleFetchError,
  applyCueOffset,
  applyOffsetToCues,
  buildVttCues,
  fetchTextWithRetry,
  isAbortError,
  parseWebVtt,
  sleepWithSignal,
} from '../../web/js/player/subtitle_fetch.js';

function response(status, body = '') {
  return { ok: status >= 200 && status < 300, status, text: async () => body };
}

function abortErrorLike() {
  return Object.assign(new Error('The operation was aborted.'), { name: 'AbortError' });
}

test('retry constants match the 3-attempt 300/900ms contract', () => {
  assert.equal(SUBTITLE_FETCH_ATTEMPTS, 3);
  assert.equal(SUBTITLE_FETCH_BASE_DELAY_MS, 300);
  for (const status of [429, 502, 503, 504]) assert.equal(RETRYABLE_STATUSES.has(status), true);
  for (const status of [400, 404, 500, 501]) assert.equal(RETRYABLE_STATUSES.has(status), false);
});

test('fetchTextWithRetry returns text on 200 with same-origin credentials and signal', async () => {
  const controller = new AbortController();
  const calls = [];
  const text = await fetchTextWithRetry('/api/v1/watch/subtitles/1/2', {
    signal: controller.signal,
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      return response(200, 'WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHi\n');
    },
  });
  assert.match(text, /^WEBVTT/);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, '/api/v1/watch/subtitles/1/2');
  assert.equal(calls[0].init.credentials, 'same-origin');
  assert.equal(calls[0].init.signal, controller.signal);
});

test('retryable HTTP statuses 429/502/503/504 retry once and succeed', async () => {
  for (const status of [429, 502, 503, 504]) {
    let calls = 0;
    const delays = [];
    const text = await fetchTextWithRetry(`/subs/${status}`, {
      fetchImpl: async () => {
        calls += 1;
        return calls === 1 ? response(status) : response(200, `ok-${status}`);
      },
      sleepImpl: async (ms) => {
        delays.push(ms);
      },
    });
    assert.equal(text, `ok-${status}`);
    assert.equal(calls, 2, `status ${status} should be retried`);
    assert.deepEqual(delays, [300], `status ${status} backoff`);
  }
});

test('503 twice then success uses 300ms + 900ms backoff and passes the signal to sleep', async () => {
  const controller = new AbortController();
  const delays = [];
  const sleepSignals = [];
  let calls = 0;
  const text = await fetchTextWithRetry('/subs/retry', {
    signal: controller.signal,
    fetchImpl: async () => {
      calls += 1;
      if (calls === 1) return response(503);
      if (calls === 2) return response(503);
      return response(200, 'recovered');
    },
    sleepImpl: async (ms, signal) => {
      delays.push(ms);
      sleepSignals.push(signal);
    },
  });
  assert.equal(text, 'recovered');
  assert.equal(calls, 3);
  assert.deepEqual(delays, [300, 900]);
  assert.equal(sleepSignals[0], controller.signal);
  assert.equal(sleepSignals[1], controller.signal);
});

test('non-retryable HTTP failures (4xx except 429, 500) fail immediately without backoff', async () => {
  for (const status of [400, 401, 403, 404, 410, 422, 500]) {
    let calls = 0;
    const delays = [];
    await assert.rejects(
      fetchTextWithRetry('/api/v1/watch/subtitles/1/2', {
        fetchImpl: async () => {
          calls += 1;
          return response(status);
        },
        sleepImpl: async (ms) => {
          delays.push(ms);
        },
      }),
      (error) => {
        assert.ok(error instanceof SubtitleFetchError);
        assert.equal(error.kind, 'http');
        assert.equal(error.status, status);
        assert.deepEqual(error.details, { attempts: 1, retries: 0, retryable: false });
        assert.equal(error.message, `Subtitle request failed with HTTP ${status}.`);
        assert.ok(!error.message.includes('/api/'));
        return true;
      },
    );
    assert.equal(calls, 1, `HTTP ${status} must not retry`);
    assert.deepEqual(delays, []);
  }
});

test('retryable HTTP failure after all attempts reports status, attempts and backoff', async () => {
  let calls = 0;
  const delays = [];
  await assert.rejects(
    fetchTextWithRetry('/api/v1/watch/subtitles/1/2', {
      fetchImpl: async () => {
        calls += 1;
        return response(503);
      },
      sleepImpl: async (ms) => {
        delays.push(ms);
      },
    }),
    (error) => {
      assert.equal(error.kind, 'http');
      assert.equal(error.status, 503);
      assert.deepEqual(error.details, { attempts: 3, retries: 2, retryable: true });
      assert.equal(error.message, 'Subtitle request failed with HTTP 503.');
      assert.ok(!error.message.includes('/api/'));
      return true;
    },
  );
  assert.equal(calls, 3);
  assert.deepEqual(delays, [300, 900]);
});

test('network errors retry, recover on success, and never leak the URL', async () => {
  let calls = 0;
  const delays = [];
  const text = await fetchTextWithRetry('/subs/net', {
    fetchImpl: async () => {
      calls += 1;
      if (calls === 1) throw new TypeError('fetch failed');
      return response(200, 'ok');
    },
    sleepImpl: async (ms) => {
      delays.push(ms);
    },
  });
  assert.equal(text, 'ok');
  assert.equal(calls, 2);
  assert.deepEqual(delays, [300]);

  const secretUrl = '/api/v1/watch/subtitles/123/secret-token';
  let failedCalls = 0;
  const failedDelays = [];
  await assert.rejects(
    fetchTextWithRetry(secretUrl, {
      fetchImpl: async () => {
        failedCalls += 1;
        throw new TypeError(`fetch failed for ${secretUrl}?token=topsecret`);
      },
      sleepImpl: async (ms) => {
        failedDelays.push(ms);
      },
    }),
    (error) => {
      assert.equal(error.kind, 'network');
      assert.equal(error.status, null);
      assert.deepEqual(error.details, { attempts: 3, retries: 2, retryable: true });
      const serialized = `${error.message} ${JSON.stringify(error.details)} ${error.stack || ''}`;
      assert.ok(!serialized.includes('secret-token'), 'URL must not leak into the error');
      assert.ok(!serialized.includes('topsecret'));
      assert.ok(!serialized.includes('/api/'));
      return true;
    },
  );
  assert.equal(failedCalls, 3);
  assert.deepEqual(failedDelays, [300, 900]);
});

test('response body read failures are treated as transient network errors', async () => {
  let calls = 0;
  const delays = [];
  const text = await fetchTextWithRetry('/subs/body', {
    fetchImpl: async () => {
      calls += 1;
      if (calls === 1) {
        return {
          ok: true,
          status: 200,
          text: async () => {
            throw new Error('stream interrupted');
          },
        };
      }
      return response(200, 'complete');
    },
    sleepImpl: async (ms) => {
      delays.push(ms);
    },
  });
  assert.equal(text, 'complete');
  assert.equal(calls, 2);
  assert.deepEqual(delays, [300]);

  let bodyFailures = 0;
  await assert.rejects(
    fetchTextWithRetry('/subs/body-exhausted', {
      fetchImpl: async () => {
        bodyFailures += 1;
        return {
          ok: true,
          status: 200,
          text: async () => {
            throw new Error('stream broke');
          },
        };
      },
      sleepImpl: async () => {},
    }),
    (error) => {
      assert.equal(error.kind, 'network');
      assert.equal(error.details.attempts, 3);
      return true;
    },
  );
  assert.equal(bodyFailures, 3);
});

test('attempts and baseDelayMs options control retry count and schedule', async () => {
  let calls = 0;
  const delays = [];
  await assert.rejects(
    fetchTextWithRetry('/subs/one', {
      attempts: 1,
      fetchImpl: async () => {
        calls += 1;
        return response(503);
      },
      sleepImpl: async (ms) => {
        delays.push(ms);
      },
    }),
    (error) => {
      assert.equal(error.status, 503);
      assert.equal(error.details.attempts, 1);
      assert.equal(error.details.retries, 0);
      assert.equal(error.details.retryable, true);
      return true;
    },
  );
  assert.equal(calls, 1);
  assert.deepEqual(delays, []);

  let calls2 = 0;
  const delays2 = [];
  const text = await fetchTextWithRetry('/subs/four', {
    attempts: 4,
    baseDelayMs: 100,
    fetchImpl: async () => {
      calls2 += 1;
      return calls2 < 4 ? response(504) : response(200, 'ok');
    },
    sleepImpl: async (ms) => {
      delays2.push(ms);
    },
  });
  assert.equal(text, 'ok');
  assert.equal(calls2, 4);
  assert.deepEqual(delays2, [100, 300, 900]);
});

test('abort before fetch, during fetch and during backoff rejects as AbortError without retrying', async () => {
  // Already aborted: no request is issued.
  const preAborted = new AbortController();
  preAborted.abort();
  let preCalls = 0;
  await assert.rejects(
    fetchTextWithRetry('/subs/abort-pre', {
      signal: preAborted.signal,
      fetchImpl: async () => {
        preCalls += 1;
        return response(200, 'x');
      },
    }),
    (error) => {
      assert.ok(isAbortError(error));
      assert.equal(error.kind, 'abort');
      assert.equal(error.name, 'AbortError');
      assert.equal(error.status, null);
      return true;
    },
  );
  assert.equal(preCalls, 0);

  // Abort while the request is in flight.
  const inflight = new AbortController();
  let inflightCalls = 0;
  const inflightDelays = [];
  const inflightPromise = fetchTextWithRetry('/subs/abort-inflight', {
    signal: inflight.signal,
    fetchImpl: async (url, init) => {
      inflightCalls += 1;
      return new Promise((resolve, reject) => {
        init.signal.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError')));
      });
    },
    sleepImpl: async (ms) => {
      inflightDelays.push(ms);
    },
  });
  inflight.abort();
  await assert.rejects(inflightPromise, (error) => isAbortError(error) && error.kind === 'abort');
  assert.equal(inflightCalls, 1);
  assert.deepEqual(inflightDelays, []);

  // Abort while waiting between attempts (real default sleep).
  const inBackoff = new AbortController();
  let backoffCalls = 0;
  const backoffPromise = fetchTextWithRetry('/subs/abort-backoff', {
    signal: inBackoff.signal,
    baseDelayMs: 80,
    fetchImpl: async () => {
      backoffCalls += 1;
      return response(503);
    },
  });
  setTimeout(() => inBackoff.abort(), 10);
  await assert.rejects(backoffPromise, (error) => isAbortError(error) && error.kind === 'abort');
  assert.equal(backoffCalls, 1);
});

test('isAbortError recognises AbortError shapes and sleepWithSignal is abortable', async () => {
  assert.equal(isAbortError(null), false);
  assert.equal(isAbortError(new Error('x')), false);
  assert.equal(isAbortError(abortErrorLike()), true);
  assert.equal(isAbortError(new DOMException('aborted', 'AbortError')), true);
  assert.equal(isAbortError({ kind: 'abort' }), true);
  assert.equal(isAbortError({ error: { name: 'AbortError' } }), true);

  const controller = new AbortController();
  const sleeping = sleepWithSignal(5_000, controller.signal);
  controller.abort();
  await assert.rejects(sleeping, (error) => isAbortError(error) && error.kind === 'abort');
  await sleepWithSignal(1, undefined);
});

test('missing source URL fails fast without calling fetch', async () => {
  let calls = 0;
  await assert.rejects(
    fetchTextWithRetry('   ', {
      fetchImpl: async () => {
        calls += 1;
        return response(200, 'x');
      },
    }),
    (error) => {
      assert.equal(error.kind, 'http');
      assert.equal(error.status, null);
      assert.equal(error.details.reason, 'missing-url');
      return true;
    },
  );
  assert.equal(calls, 0);
});

// --- WebVTT parsing ---------------------------------------------------------

test('parseWebVtt handles BOM, CRLF, header, NOTE/STYLE/REGION blocks, cue ids, settings and multi-line cues', () => {
  const vtt = [
    '\uFEFFWEBVTT - English',
    'Kind: captions',
    '',
    'NOTE this note contains an --> arrow',
    'and continues on another line',
    '',
    'STYLE',
    '::cue { color: yellow; }',
    '',
    'REGION',
    'id:fred',
    'width:40%',
    '',
    'cue-id-1',
    '00:00:01.000 --> 00:00:03.500 align:start position:10% line:85%',
    'Hello <i>world</i>',
    'Second line',
    '',
    '01:02.250 --> 01:04.000',
    'Short form',
    '',
    '1:02:03.004 --> 1:02:05.500',
    'Hour form',
    '',
  ].join('\r\n');
  const parsed = parseWebVtt(vtt);
  assert.equal(parsed.cues.length, 3);
  assert.deepEqual(parsed.cues[0], {
    startMs: 1000,
    endMs: 3500,
    text: 'Hello <i>world</i>\nSecond line',
    settings: 'align:start position:10% line:85%',
  });
  assert.deepEqual(parsed.cues[1], { startMs: 62_250, endMs: 64_000, text: 'Short form', settings: '' });
  assert.deepEqual(parsed.cues[2], { startMs: 3_723_004, endMs: 3_725_500, text: 'Hour form', settings: '' });
  assert.deepEqual(parsed.styles, ['::cue { color: yellow; }']);
});

test('parseWebVtt accepts header metadata, missing blank line after WEBVTT, and cue ids', () => {
  const metadata = [
    'WEBVTT',
    'Kind: captions',
    'Language: en',
    '',
    '00:00:01.000 --> 00:00:02.000',
    'With metadata header',
    '',
  ].join('\n');
  assert.deepEqual(parseWebVtt(metadata).cues, [{ startMs: 1000, endMs: 2000, text: 'With metadata header', settings: '' }]);

  const noBlankLine = [
    'WEBVTT',
    '00:00:01.000 --> 00:00:02.000',
    'First cue glued to header',
    '',
    '00:00:03.000 --> 00:00:04.000',
    'Second cue',
    '',
  ].join('\n');
  assert.deepEqual(
    parseWebVtt(noBlankLine).cues.map((cue) => cue.text),
    ['First cue glued to header', 'Second cue'],
  );

  const withIds = [
    'WEBVTT',
    '',
    'cue-id',
    '00:00:01.000 --> 00:00:02.000',
    'With id',
    '',
    '00:00:03.000 --> 00:00:04.000',
    'Without id',
    '',
  ].join('\n');
  assert.deepEqual(
    parseWebVtt(withIds).cues.map((cue) => cue.text),
    ['With id', 'Without id'],
  );
});

test('parseWebVtt tolerates comma millisecond separators and short fractions', () => {
  const parsed = parseWebVtt(
    ['WEBVTT', '', '00:00:01,500 --> 00:00:02,750', 'Comma', '', '00:00:03.5 --> 00:00:04.50', 'Short frac', ''].join('\n'),
  );
  assert.deepEqual(
    parsed.cues.map((cue) => [cue.startMs, cue.endMs, cue.text]),
    [
      [1500, 2750, 'Comma'],
      [3500, 4500, 'Short frac'],
    ],
  );
});

test('parseWebVtt returns empty cues for empty, invalid or malformed input without throwing', () => {
  for (const value of ['', '   \n\n', null, undefined, 42, {}, 'not a subtitle at all']) {
    assert.deepEqual(parseWebVtt(value), { cues: [], styles: [] });
  }
  const malformed = [
    'WEBVTT',
    '',
    '00:00:01.000 --> 00:00:02.000',
    '',
    '00:00:03.000 --> 00:00:02.000',
    'End before start',
    '',
    '00:00:60.000 --> 00:00:61.000',
    'Seconds out of range',
    '',
    '00:60:00.000 --> 00:61:00.000',
    'Minutes out of range with hours',
    '',
    '00:00:07.000 -> 00:00:08.000',
    'Bad arrow',
    '',
    '00:00:09.000 --> 00:00:10.000',
    'Valid after malformed',
    '',
  ].join('\n');
  assert.deepEqual(parseWebVtt(malformed).cues, [{ startMs: 9000, endMs: 10_000, text: 'Valid after malformed', settings: '' }]);
});

// --- Cue offsets ------------------------------------------------------------

test('applyOffsetToCues shifts timings without mutating input and clamps at zero', () => {
  const parsed = parseWebVtt(
    ['WEBVTT', '', '00:00:01.000 --> 00:00:02.000 align:start', 'A', '', '00:00:05.000 --> 00:00:06.500', 'B', ''].join('\n'),
  );
  const original = JSON.parse(JSON.stringify(parsed.cues));

  const later = applyOffsetToCues(parsed.cues, 500);
  assert.deepEqual(
    later.map((cue) => [cue.startMs, cue.endMs]),
    [
      [1500, 2500],
      [5500, 7000],
    ],
  );
  assert.equal(later[0].text, 'A');
  assert.equal(later[0].settings, 'align:start');
  assert.deepEqual(parsed.cues, original, 'input cues must not be mutated');

  const earlier = applyOffsetToCues(parsed.cues, -2000);
  assert.deepEqual(
    earlier.map((cue) => [cue.startMs, cue.endMs]),
    [
      [0, 0],
      [3000, 4500],
    ],
  );
  assert.deepEqual(parsed.cues, original, 'clamping must not mutate the originals');

  assert.equal(applyCueOffset, applyOffsetToCues);
  assert.deepEqual(applyOffsetToCues([], 500), []);
  assert.deepEqual(applyOffsetToCues(null, 500), []);
  assert.deepEqual(
    applyOffsetToCues([{ startMs: 1000, endMs: 2000, text: 'x', settings: '' }], Number.NaN),
    [{ startMs: 1000, endMs: 2000, text: 'x', settings: '' }],
  );
});

test('buildVttCues returns seconds tuples for VTTCue and accepts parsed objects or cue arrays', () => {
  const parsed = parseWebVtt(
    ['WEBVTT', '', '00:00:01.000 --> 00:00:02.000 align:end', 'A', '', '00:00:05.000 --> 00:00:06.500', 'B', ''].join('\n'),
  );
  const built = buildVttCues(parsed, 500);
  assert.deepEqual(built, [
    { startTime: 1.5, endTime: 2.5, text: 'A' },
    { startTime: 5.5, endTime: 7, text: 'B' },
  ]);
  for (const entry of built) assert.deepEqual(Object.keys(entry), ['startTime', 'endTime', 'text']);
  assert.deepEqual(buildVttCues(parsed.cues, 0), [
    { startTime: 1, endTime: 2, text: 'A' },
    { startTime: 5, endTime: 6.5, text: 'B' },
  ]);
  assert.deepEqual(buildVttCues(null, 0), []);
  assert.deepEqual(buildVttCues({ cues: [] }, 500), []);
  assert.deepEqual(buildVttCues([], 500), []);
});
