import { describe, expect, it } from 'vitest';
import { compareText } from './compare';

describe('comparison highlights', () => {
  it.each([
    ['same words', 'same words'],
    ['old word', 'new word'],
    ['', 'added'],
    ['removed', ''],
    ['আমি বাংলা বলি।', 'আমি বাংলায় বলি।'],
    ['one\n\ntwo', 'one\nthree'],
    ['one two one', 'one three one'],
  ])('preserves both complete texts: %s', (a, b) => {
    const [left, right] = compareText(a, b);
    expect(left.map((p) => p.text).join('')).toBe(a);
    expect(right.map((p) => p.text).join('')).toBe(b);
    if (a === b) expect(left.every((p) => !p.changed)).toBe(true);
  });
  it('highlights the changed passage, excluding matching edges', () => {
    const [left, right] = compareText('the old plan works', 'the new plan works');
    expect(left.find((p) => p.changed)?.text).toBe('old');
    expect(right.find((p) => p.changed)?.text).toBe('new');
  });
});
