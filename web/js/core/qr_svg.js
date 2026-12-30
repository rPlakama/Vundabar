// Vundabar Web Shell — Zero-dependency pure JS QR Code SVG generator.
// ISO/IEC 18004 Model 2: Byte mode, Versions 1–10, EC levels L/M, GF(256)
// Reed-Solomon, 8-mask penalty evaluation, BCH format/version info.
// Strict CSP-safe: DOM SVG APIs only, zero inline `style=""` attributes.

const SVG_NS = 'http://www.w3.org/2000/svg';
const FINDER_LIKE = [1, 0, 1, 1, 1, 0, 1, 0, 0, 0, 0];
const EC_FORMAT_BITS = { L: 1, M: 0 };

// GF(256) exp/log tables for x^8 + x^4 + x^3 + x^2 + 1 (0x11d).
const GF_EXP = new Uint8Array(512);
const GF_LOG = new Uint8Array(256);
for (let i = 0, x = 1; i < 255; i += 1) {
  GF_EXP[i] = x;
  GF_LOG[x] = i;
  x = (x << 1) ^ (x & 0x80 ? 0x11d : 0);
}
for (let i = 255; i < 512; i += 1) GF_EXP[i] = GF_EXP[i - 255];

const gfMul = (a, b) => (a === 0 || b === 0 ? 0 : GF_EXP[GF_LOG[a] + GF_LOG[b]]);

function rsComputeEc(data, ecLen) {
  let gen = new Uint8Array([1]);
  for (let i = 0; i < ecLen; i += 1) {
    const next = new Uint8Array(gen.length + 1);
    const root = GF_EXP[i];
    for (let j = 0; j < gen.length; j += 1) {
      next[j] ^= gen[j];
      next[j + 1] ^= gfMul(gen[j], root);
    }
    gen = next;
  }
  const rem = new Uint8Array(ecLen);
  for (let i = 0; i < data.length; i += 1) {
    const factor = data[i] ^ rem[0];
    rem.copyWithin(0, 1);
    rem[ecLen - 1] = 0;
    if (factor) {
      for (let j = 0; j < ecLen; j += 1) rem[j] ^= gfMul(gen[j + 1], factor);
    }
  }
  return rem;
}

// ISO/IEC 18004 Table 9: [ecPerBlock, g1Blocks, g1Data, g2Blocks, g2Data] (v1..v10).
const EC_SPECS = {
  L: [
    null,
    [7, 1, 19, 0, 0], [10, 1, 34, 0, 0], [15, 1, 55, 0, 0], [20, 1, 80, 0, 0],
    [26, 1, 108, 0, 0], [18, 2, 68, 0, 0], [20, 2, 78, 0, 0], [24, 2, 97, 0, 0],
    [30, 2, 116, 0, 0], [18, 2, 68, 2, 69],
  ],
  M: [
    null,
    [10, 1, 16, 0, 0], [16, 1, 28, 0, 0], [26, 1, 44, 0, 0], [18, 2, 32, 0, 0],
    [24, 2, 43, 0, 0], [16, 4, 27, 0, 0], [18, 4, 31, 0, 0], [22, 2, 38, 2, 39],
    [22, 3, 36, 2, 37], [26, 4, 43, 1, 44],
  ],
};

// ISO/IEC 18004 Table E.1 alignment pattern center coordinates (v1..v10).
const ALIGNMENT_CENTERS = [
  null, [], [6, 18], [6, 22], [6, 26], [6, 30], [6, 34],
  [6, 22, 38], [6, 24, 42], [6, 26, 46], [6, 28, 50],
];

function utf8Bytes(text) {
  if (typeof TextEncoder === 'function') return new TextEncoder().encode(String(text));
  const str = String(text);
  const out = [];
  for (let i = 0; i < str.length; i += 1) {
    let code = str.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < str.length) {
      const low = str.charCodeAt(i + 1);
      if (low >= 0xdc00 && low <= 0xdfff) {
        code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
        i += 1;
      }
    }
    if (code < 0x80) out.push(code);
    else if (code < 0x800) out.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
    else if (code < 0x10000) out.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
    else out.push(0xf0 | (code >> 18), 0x80 | ((code >> 12) & 0x3f), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
  }
  return new Uint8Array(out);
}

const totalDataCodewords = (spec) => spec[1] * spec[2] + spec[3] * spec[4];

function chooseVersion(byteLen, ecLevel) {
  const table = EC_SPECS[ecLevel];
  for (let v = 1; v <= 10; v += 1) {
    const countBits = v <= 9 ? 8 : 16;
    if (4 + countBits + byteLen * 8 <= totalDataCodewords(table[v]) * 8) return v;
  }
  throw new RangeError(`QR payload too large (${byteLen} bytes) for version 10 level ${ecLevel}`);
}

function pushBits(target, value, width) {
  for (let i = width - 1; i >= 0; i -= 1) target.push((value >>> i) & 1);
}

function buildDataCodewords(bytes, version, spec) {
  const dataLen = totalDataCodewords(spec);
  const bits = [];
  pushBits(bits, 0b0100, 4); // Byte mode indicator
  pushBits(bits, bytes.length, version <= 9 ? 8 : 16);
  for (let i = 0; i < bytes.length; i += 1) pushBits(bits, bytes[i], 8);
  const term = Math.min(4, dataLen * 8 - bits.length);
  for (let i = 0; i < term; i += 1) bits.push(0);
  while (bits.length % 8 !== 0) bits.push(0);

  const out = new Uint8Array(dataLen);
  const filled = bits.length / 8;
  for (let i = 0; i < filled; i += 1) {
    let byte = 0;
    for (let b = 0; b < 8; b += 1) byte = (byte << 1) | bits[i * 8 + b];
    out[i] = byte;
  }
  for (let i = filled; i < dataLen; i += 1) out[i] = (i - filled) % 2 === 0 ? 0xec : 0x11;
  return out;
}

function interleaveBlocks(dataCodewords, spec) {
  const [ecPerBlock, g1Count, g1Data, g2Count, g2Data] = spec;
  const totalBlocks = g1Count + g2Count;
  const dataBlocks = [];
  const ecBlocks = [];
  let offset = 0;
  let maxDataLen = 0;
  for (let i = 0; i < totalBlocks; i += 1) {
    const len = i < g1Count ? g1Data : g2Data;
    const block = dataCodewords.subarray(offset, offset + len);
    offset += len;
    dataBlocks.push(block);
    ecBlocks.push(rsComputeEc(block, ecPerBlock));
    if (len > maxDataLen) maxDataLen = len;
  }
  const out = new Uint8Array(dataCodewords.length + totalBlocks * ecPerBlock);
  let pos = 0;
  for (let i = 0; i < maxDataLen; i += 1) {
    for (let b = 0; b < totalBlocks; b += 1) {
      if (i < dataBlocks[b].length) out[pos++] = dataBlocks[b][i];
    }
  }
  for (let i = 0; i < ecPerBlock; i += 1) {
    for (let b = 0; b < totalBlocks; b += 1) out[pos++] = ecBlocks[b][i];
  }
  return out;
}

function buildFunctionGrid(version) {
  const size = 17 + version * 4;
  const modules = new Uint8Array(size * size);
  const isFunc = new Uint8Array(size * size);
  const setFunc = (r, c, dark) => {
    const idx = r * size + c;
    modules[idx] = dark ? 1 : 0;
    isFunc[idx] = 1;
  };
  const drawFinder = (top, left) => {
    for (let dr = -1; dr <= 7; dr += 1) {
      for (let dc = -1; dc <= 7; dc += 1) {
        const r = top + dr;
        const c = left + dc;
        if (r < 0 || r >= size || c < 0 || c >= size) continue;
        const inOuter = dr >= 0 && dr <= 6 && dc >= 0 && dc <= 6;
        const onBorder = dr === 0 || dr === 6 || dc === 0 || dc === 6;
        const inCenter = dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4;
        setFunc(r, c, inOuter && (onBorder || inCenter));
      }
    }
  };
  drawFinder(0, 0);
  drawFinder(0, size - 7);
  drawFinder(size - 7, 0);

  for (let i = 8; i < size - 8; i += 1) {
    const dark = i % 2 === 0;
    setFunc(6, i, dark);
    setFunc(i, 6, dark);
  }
  const centers = ALIGNMENT_CENTERS[version];
  for (const cr of centers) {
    for (const cc of centers) {
      if ((cr === 6 && cc === 6) || (cr === 6 && cc === size - 7) || (cr === size - 7 && cc === 6)) continue;
      for (let dr = -2; dr <= 2; dr += 1) {
        for (let dc = -2; dc <= 2; dc += 1) setFunc(cr + dr, cc + dc, Math.max(Math.abs(dr), Math.abs(dc)) !== 1);
      }
    }
  }
  for (let i = 0; i <= 8; i += 1) {
    if (i !== 6) {
      setFunc(8, i, false);
      setFunc(i, 8, false);
    }
  }
  for (let i = 0; i < 8; i += 1) {
    setFunc(8, size - 1 - i, false);
    if (i < 7) setFunc(size - 1 - i, 8, false);
  }
  setFunc(size - 8, 8, true);

  if (version >= 7) {
    let rem = version << 12;
    for (let i = 17; i >= 12; i -= 1) if ((rem >>> i) & 1) rem ^= 0x1f25 << (i - 12);
    const bits = (version << 12) | rem;
    for (let i = 0; i < 18; i += 1) {
      const dark = ((bits >>> i) & 1) === 1;
      const a = size - 11 + (i % 3);
      const b = Math.floor(i / 3);
      setFunc(a, b, dark);
      setFunc(b, a, dark);
    }
  }
  return { size, modules, isFunc };
}

function writeFormatInfo(modules, size, ecLevel, mask) {
  const data = (EC_FORMAT_BITS[ecLevel] << 3) | mask;
  let rem = data << 10;
  for (let i = 14; i >= 10; i -= 1) if ((rem >>> i) & 1) rem ^= 0x537 << (i - 10);
  const bits = ((data << 10) | rem) ^ 0x5412;
  const bit = (i) => (bits >>> i) & 1;

  for (let i = 0; i <= 5; i += 1) modules[i * size + 8] = bit(i);
  modules[7 * size + 8] = bit(6);
  modules[8 * size + 8] = bit(7);
  modules[8 * size + 7] = bit(8);
  for (let i = 9; i < 15; i += 1) modules[8 * size + (14 - i)] = bit(i);
  for (let i = 0; i < 8; i += 1) modules[8 * size + (size - 1 - i)] = bit(i);
  for (let i = 8; i < 15; i += 1) modules[(size - 15 + i) * size + 8] = bit(i);
  modules[(size - 8) * size + 8] = 1;
}

function placeDataCodewords(modules, isFunc, size, codewords) {
  const totalBits = codewords.length * 8;
  let bitIdx = 0;
  let upward = true;
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right -= 1;
    for (let vert = 0; vert < size; vert += 1) {
      const r = upward ? size - 1 - vert : vert;
      for (let j = 0; j < 2; j += 1) {
        const idx = r * size + (right - j);
        if (isFunc[idx]) continue;
        if (bitIdx < totalBits) {
          modules[idx] = (codewords[bitIdx >>> 3] >>> (7 - (bitIdx & 7))) & 1;
          bitIdx += 1;
        }
      }
    }
    upward = !upward;
  }
}

function maskBit(mask, r, c) {
  switch (mask) {
    case 0: return (r + c) % 2 === 0;
    case 1: return r % 2 === 0;
    case 2: return c % 3 === 0;
    case 3: return (r + c) % 3 === 0;
    case 4: return (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0;
    case 5: return ((r * c) % 2) + ((r * c) % 3) === 0;
    case 6: return (((r * c) % 2) + ((r * c) % 3)) % 2 === 0;
    default: return (((r + c) % 2) + ((r * c) % 3)) % 2 === 0;
  }
}

function applyMask(base, isFunc, size, mask) {
  const out = new Uint8Array(base);
  for (let r = 0; r < size; r += 1) {
    for (let c = 0; c < size; c += 1) {
      const idx = r * size + c;
      if (!isFunc[idx] && maskBit(mask, r, c)) out[idx] ^= 1;
    }
  }
  return out;
}

function linePenalty(modules, size, isRow) {
  let penalty = 0;
  const at = isRow ? (i, j) => modules[i * size + j] : (i, j) => modules[j * size + i];
  for (let i = 0; i < size; i += 1) {
    let runColor = at(i, 0);
    let runLen = 1;
    for (let j = 1; j < size; j += 1) {
      const val = at(i, j);
      if (val === runColor) {
        runLen += 1;
        if (runLen === 5) penalty += 3;
        else if (runLen > 5) penalty += 1;
      } else {
        runColor = val;
        runLen = 1;
      }
      if (j >= 10) {
        let matchA = true;
        let matchB = true;
        for (let k = 0; k < 11; k += 1) {
          const v = at(i, j - 10 + k);
          if (v !== FINDER_LIKE[k]) matchA = false;
          if (v !== FINDER_LIKE[10 - k]) matchB = false;
          if (!matchA && !matchB) break;
        }
        if (matchA) penalty += 40;
        if (matchB) penalty += 40;
      }
    }
  }
  return penalty;
}

function scorePenalty(modules, size) {
  let penalty = linePenalty(modules, size, true) + linePenalty(modules, size, false);
  let dark = 0;
  for (let r = 0; r < size; r += 1) {
    const rowOff = r * size;
    for (let c = 0; c < size; c += 1) {
      const v = modules[rowOff + c];
      dark += v;
      if (
        r < size - 1 && c < size - 1 &&
        v === modules[rowOff + c + 1] &&
        v === modules[rowOff + size + c] &&
        v === modules[rowOff + size + c + 1]
      ) penalty += 3;
    }
  }
  const total = size * size;
  return penalty + Math.floor(Math.abs(dark * 20 - total * 10) / total) * 10;
}

/**
 * Encode `text` into a QR Code matrix (`modules` is row-major `Uint8Array` of 0/1).
 */
export function encodeQrMatrix(text, { ecLevel = 'M' } = {}) {
  const level = ecLevel === 'L' ? 'L' : 'M';
  const bytes = utf8Bytes(text);
  const version = chooseVersion(bytes.length, level);
  const spec = EC_SPECS[level][version];
  const interleaved = interleaveBlocks(buildDataCodewords(bytes, version, spec), spec);
  const { size, modules: base, isFunc } = buildFunctionGrid(version);
  placeDataCodewords(base, isFunc, size, interleaved);

  let bestMask = 0;
  let bestScore = Infinity;
  let bestModules = null;
  for (let mask = 0; mask < 8; mask += 1) {
    const candidate = applyMask(base, isFunc, size, mask);
    writeFormatInfo(candidate, size, level, mask);
    const score = scorePenalty(candidate, size);
    if (score < bestScore) {
      bestScore = score;
      bestMask = mask;
      bestModules = candidate;
    }
  }
  return { size, version, ecLevel: level, mask: bestMask, modules: bestModules };
}

function buildModulesPath(modules, size, quietZone) {
  const parts = [];
  for (let r = 0; r < size; r += 1) {
    const rowOff = r * size;
    const y = r + quietZone;
    for (let c = 0; c < size; ) {
      if (!modules[rowOff + c]) {
        c += 1;
        continue;
      }
      const start = c;
      while (c < size && modules[rowOff + c]) c += 1;
      parts.push(`M${start + quietZone} ${y}h${c - start}v1h-${c - start}z`);
    }
  }
  return parts.join('');
}

/**
 * Render `text` as a CSP-safe `<svg>` element with a white quiet zone and a
 * single merged `<path>` for dark modules. Zero inline `style=""` attributes.
 */
export function createQrSvg(
  text,
  { size = 220, label = 'QR code for quick sign-in', ecLevel = 'M', quietZone = 4 } = {},
) {
  const { size: count, modules } = encodeQrMatrix(text, { ecLevel });
  const pad = Number.isFinite(Number(quietZone)) && Number(quietZone) >= 0 ? Math.trunc(Number(quietZone)) : 4;
  const px = Number.isFinite(Number(size)) && Number(size) > 0 ? Math.trunc(Number(size)) : 220;
  const total = count + pad * 2;

  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('class', 'qr-login-svg');
  svg.setAttribute('viewBox', `0 0 ${total} ${total}`);
  svg.setAttribute('width', String(px));
  svg.setAttribute('height', String(px));
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-label', String(label || 'QR code for quick sign-in'));
  svg.setAttribute('shape-rendering', 'crispEdges');
  svg.setAttribute('focusable', 'false');

  const bg = document.createElementNS(SVG_NS, 'rect');
  bg.setAttribute('width', String(total));
  bg.setAttribute('height', String(total));
  bg.setAttribute('fill', '#ffffff');
  svg.appendChild(bg);

  const path = document.createElementNS(SVG_NS, 'path');
  path.setAttribute('d', buildModulesPath(modules, count, pad));
  path.setAttribute('fill', '#000000');
  svg.appendChild(path);
  return svg;
}
