import { readFileSync } from 'node:fs';
import { parse } from 'postcss';
import { expect, it } from 'vitest';

const tokens = parse(readFileSync('src/styles/globals.css', 'utf8'));

function luminance(rgb: string) {
  const [r, g, b] = rgb.trim().split(/\s+/).map((channel) => {
    const value = Number(channel) / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

it.each([
  [':root', '--accent', '--accent-soft'],
  [':root.dark', '--accent', '--accent-soft'],
  [':root', '--panel', '--danger'],
  [':root.dark', '--panel', '--danger'],
])('keeps %s text %s readable on %s', (selector, foreground, surface) => {
  const colors = new Map<string, number>();
  tokens.walkRules(selector, (rule) => {
    rule.walkDecls((decl) => {
      if (decl.prop === foreground || decl.prop === surface) colors.set(decl.prop, luminance(decl.value));
    });
  });
  const text = colors.get(foreground)!;
  const background = colors.get(surface)!;
  const contrast = (Math.max(text, background) + 0.05) / (Math.min(text, background) + 0.05);
  expect(contrast).toBeGreaterThanOrEqual(4.5);
});
