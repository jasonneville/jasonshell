/**
 * Attachment for the 2x2 matrix glyph of a grouped task capsule: gives every crisp-edged cell the
 * same whole physical-pixel side, because equal CSS lengths rasterize differently at fractional DPI/zoom.
 */
export function sizeTaskGroupGlyph(node: SVGSVGElement) {
  const sizeCells = () => {
    const scale = (node.getScreenCTM?.()?.a ?? 1) * window.devicePixelRatio;
    if (!Number.isFinite(scale) || scale <= 0) return;
    const side = String(Math.max(1, Math.round(3 * scale)) / scale);
    for (const cell of node.querySelectorAll('rect')) {
      cell.setAttribute('width', side);
      cell.setAttribute('height', side);
    }
  };
  const observer = new ResizeObserver(sizeCells);
  observer.observe(node, { box: 'device-pixel-content-box' });
  window.addEventListener('resize', sizeCells);
  sizeCells();
  return () => {
    observer.disconnect();
    window.removeEventListener('resize', sizeCells);
  };
}
