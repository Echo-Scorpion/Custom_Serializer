/** Deterministic order within each fresh process. */
export function shuffler(run) {
  let seed = 0x70251 ^ run;
  return (values) => {
    for (let i = values.length - 1; i > 0; --i) {
      seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
      const j = Math.floor(((i + 1) * seed) / 4294967296);
      [values[i], values[j]] = [values[j], values[i]];
    }
  };
}
