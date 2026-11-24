function playEnter(element: HTMLElement, edge: 'top' | 'bottom'): void {
  if (typeof element.animate !== 'function' || document.hidden) return;
  if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const style = getComputedStyle(element);
  element.animate(
    [{ opacity: 0.4, transform: `translateY(${edge === 'top' ? -6 : 6}px)` }, { opacity: 1, transform: 'none' }],
    {
      duration: Number.parseFloat(style.getPropertyValue('--js-duration-normal')) || 160,
      easing: style.getPropertyValue('--js-ease-decelerate').trim() || 'ease-out'
    }
  );
}

/**
 * Attachment that plays the panel enter motion when its persistent native window
 * is shown. There is no exit motion: native code owns when a panel hides.
 */
export function panelEnter(edge: 'top' | 'bottom' = 'top') {
  return (element: HTMLElement) => {
    const onVisibility = () => playEnter(element, edge);
    document.addEventListener('visibilitychange', onVisibility);
    playEnter(element, edge);
    return () => document.removeEventListener('visibilitychange', onVisibility);
  };
}
