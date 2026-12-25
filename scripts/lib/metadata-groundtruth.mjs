// Vundabar literature metadata audit — inventory + container ground-truth
// collection wrapper (writes inventory.json + groundtruth.json artifacts).

import { join } from 'node:path';
import { collectGroundtruth } from './metadata-containers.mjs';
import { writeJson } from './metadata-common.mjs';

/**
 * Walk the literature directory read-only: inventory (all files, non-media
 * classification, per-library counts) + declared container metadata
 * (ComicInfo / EPUB OPF / PDF Info / CBR listing) for every media file under
 * the selected library roots. Writes both artifacts and returns them.
 */
export async function recordInventoryAndGroundtruth({ literatureDir, libraries, outputDir, log }) {
  const { inventory, groundtruth } = await collectGroundtruth({ literatureDir, libraries, log });
  writeJson(join(outputDir, 'inventory.json'), inventory);
  writeJson(join(outputDir, 'groundtruth.json'), groundtruth);
  return { inventory, groundtruth };
}
