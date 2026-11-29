import type { KeyboardEvent } from 'react';

/** Move focus and selection together within a single-choice group. */
export function navigateChoice(event: KeyboardEvent<HTMLButtonElement>) {
  const current = event.currentTarget;
  const group = current.parentElement;
  if (!group || event.altKey || event.ctrlKey || event.metaKey) return;
  const choices = Array.from(group.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
  const index = choices.indexOf(current);
  const directions: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1 };
  if (group.getAttribute('role') === 'radiogroup') Object.assign(directions, { ArrowUp: -1, ArrowDown: 1 });
  let next: number;
  if (event.key === 'Home') next = 0;
  else if (event.key === 'End') next = choices.length - 1;
  else if (event.key in directions) next = (index + directions[event.key] + choices.length) % choices.length;
  else return;
  event.preventDefault();
  choices[next].focus();
  choices[next].click();
}
