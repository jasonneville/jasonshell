// Network card hover timing (native `network-card` window driven by the top bar). Plain `.ts` so node tests can import it.

/** The pointer rests on (or focus lands on) the network readout this long before the card is shown. */
export const NETWORK_CARD_SHOW_DELAY_MS = 180;

/** After the pointer leaves the readout, the card is hidden this long later unless the pointer comes back. */
export const NETWORK_CARD_HIDE_DELAY_MS = 150;
