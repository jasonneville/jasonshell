import { render, screen, within } from '@testing-library/svelte';
import { expect, it } from 'vitest';
import StackMarkdownPreview from '../../src/components/StackMarkdownPreview.svelte';

it('renders headings, inline emphasis, lists and fenced code as semantic content', () => {
  render(StackMarkdownPreview, { source: '# Title\n\nSome **bold** and `code` text.\n\n- one\n- two\n\n1. first\n2. second\n\n```ts\nconst x = 1;\n```' });
  expect(screen.getByRole('heading', { level: 1, name: 'Title' })).toBeTruthy();
  expect(screen.getByText('bold').tagName).toBe('STRONG');
  expect(screen.getByText('code').tagName).toBe('CODE');
  const lists = screen.getAllByRole('list');
  expect(lists.map((list) => list.tagName)).toEqual(['UL', 'OL']);
  expect(within(lists[0]).getAllByRole('listitem').map((item) => item.textContent)).toEqual(['one', 'two']);
  expect(screen.getByText('const x = 1;')).toBeTruthy();
});

it('renders tables with header cells and column alignment', () => {
  render(StackMarkdownPreview, { source: '| Name | Qty |\n| :--- | ---: |\n| apple | 3 |' });
  const table = screen.getByRole('table');
  expect(within(table).getAllByRole('columnheader').map((cell) => cell.textContent)).toEqual(['Name', 'Qty']);
  expect((within(table).getByText('3') as HTMLElement).style.textAlign).toBe('right');
  expect((within(table).getByText('apple') as HTMLElement).style.textAlign).toBe('left');
});

it('shows an empty state for blank input', () => {
  render(StackMarkdownPreview, { source: '   ' });
  expect(screen.getByText('Nothing to preview')).toBeTruthy();
  expect(screen.getByRole('article', { name: 'Markdown preview' })).toBeTruthy();
});

it('treats raw html in the source as text, never as elements', () => {
  const { container } = render(StackMarkdownPreview, { source: '<img src=x onerror="window.__pwned=1"> and <script>alert(1)</script>' });
  expect(container.querySelector('img')).toBeNull();
  expect(container.querySelector('script')).toBeNull();
  expect(screen.getByText(/onerror/)).toBeTruthy();
});

it('updates when the source prop changes', async () => {
  const { rerender } = render(StackMarkdownPreview, { source: '# One' });
  await rerender({ source: '## Two' });
  expect(screen.queryByRole('heading', { name: 'One' })).toBeNull();
  expect(screen.getByRole('heading', { level: 2, name: 'Two' })).toBeTruthy();
});

it('marks the preview article as a native copy region so selected text gets the native Copy menu', () => {
  render(StackMarkdownPreview, { source: '# Title\n\nparagraph text' });
  const article = screen.getByRole('article', { name: 'Markdown preview' });
  expect(article.hasAttribute('data-native-copy-region')).toBe(true);
  expect(article.contains(screen.getByText('paragraph text'))).toBe(true);
});

it('keeps the copy-region marker on the empty state too', () => {
  render(StackMarkdownPreview, { source: '' });
  expect(screen.getByRole('article', { name: 'Markdown preview' }).hasAttribute('data-native-copy-region')).toBe(true);
});
