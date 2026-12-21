// A sharp-text refresh can come as several pictures, one per place that changed. They're held
// here until all of them are in: shown one by one, a new one would be seen next to what the
// others are about to replace.

export class LosslessParts {
  #waiting = new Map(); // stream:capture time -> the parts here so far

  /** The whole refresh (`[{ h, bitmap }]`) once part `h` completes it, else undefined. */
  add(h, bitmap) {
    if (!(h.parts > 1)) return [{ h, bitmap }];
    const key = `${h.stream}:${h.capture_us}`;
    const parts = this.#waiting.get(key) ?? [];
    parts.push({ h, bitmap });
    if (parts.length < h.parts) {
      this.#waiting.set(key, parts);
      return undefined;
    }
    this.#waiting.delete(key);
    return parts;
  }

  /** The connection ended: the rest isn't coming. */
  clear() {
    for (const parts of this.#waiting.values()) closeAll(parts);
    this.#waiting.clear();
  }
}

export function closeAll(parts) {
  for (const { bitmap } of parts) bitmap.close();
}
