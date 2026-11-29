export type DiffPart = { text: string; changed: boolean };

/** Highlight the differing span. Bounded linear work even for very long dictations. */
export function compareText(left: string, right: string): [DiffPart[], DiffPart[]] {
  const a = left.match(/\s+|\S+/g) ?? [];
  const b = right.match(/\s+|\S+/g) ?? [];
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let end = 0;
  while (
    end < a.length - start &&
    end < b.length - start &&
    a[a.length - 1 - end] === b[b.length - 1 - end]
  )
    end++;
  const parts = (words: string[]) =>
    [
      { text: words.slice(0, start).join(''), changed: false },
      { text: words.slice(start, words.length - end).join(''), changed: true },
      { text: end ? words.slice(-end).join('') : '', changed: false },
    ].filter((p) => p.text);
  return [parts(a), parts(b)];
}
