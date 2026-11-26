/**
 * Text for a visually hidden polite live region. Repeating the same sentence (the same item moved back
 * and forth) still changes the text, so assistive technology reads it again.
 */
export class LiveAnnouncer {
  message = $state('');

  announce(text: string) {
    this.message = this.message === text ? `${text} ` : text;
  }
}
