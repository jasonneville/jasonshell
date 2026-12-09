// The island weather radar map: MapLibre GL JS over OpenFreeMap vector tiles (radarStyle.ts) with one RainViewer raster
// layer per radar frame. This is the ONLY module that touches maplibre-gl (component tests mock it); the library is loaded
// lazily the first time a radar is shown. Every request MapLibre makes uses the `jsmap://` scheme and is answered by the
// `weather_map_resource` command (Rust validates the url, fetches and caches upstream), so the page never reaches the
// network itself and the packaged CSP stays unchanged. The worker is a same-origin asset (no blob: / data: worker).
import workerUrl from 'maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url';
import { weatherMapResource } from '../../ipc/rawCommands';
import { RADAR_HOME_ZOOM, RADAR_MAX_ZOOM, RADAR_MIN_ZOOM, buildRadarStyle, localIdeographFont, toResourceUrl } from './radarStyle';

type MapLibre = typeof import('maplibre-gl');
type LibMap = import('maplibre-gl').Map;

/** RainViewer serves radar tiles up to z7; MapLibre overzooms beyond. */
const RADAR_TILE_MAXZOOM = 7;
const RADAR_OPACITY = 0.85;
/** Keyboard / button moves ease this long unless the user prefers reduced motion. */
const EASE_MS = 200;

export interface RadarCity {
  latitude: number;
  longitude: number;
}

export interface RadarFrameRef {
  time: number;
  id: string;
}

export interface RadarMapOptions {
  /** The OpenMapTiles name language of the labels (mapLanguage()). */
  lang: string;
  city: RadarCity;
  reducedMotion: boolean;
  /** The map can no longer draw (WebGL context lost). */
  onFail?: () => void;
}

export interface RadarViewState {
  /** The current (fractional) zoom. */
  zoom: number;
  /** Where the zoom is heading: the end of a running button / key ease, else the current zoom (the limits apply to it). */
  targetZoom: number;
  /** Centred on the city at the home zoom. */
  atHome: boolean;
}

export interface RadarMapHandle {
  setCity(city: RadarCity): void;
  setFrames(frames: readonly RadarFrameRef[]): void;
  showFrame(index: number): void;
  zoomBy(step: number): void;
  panBy(dx: number, dy: number): void;
  recenter(): void;
  onView(listener: (view: RadarViewState) => void): () => void;
  destroy(): void;
}

let library: MapLibre | null = null;
let loading: Promise<MapLibre> | null = null;

/** Load maplibre-gl once (dynamic import), point it at the same-origin worker and route `jsmap://` through IPC. */
export function loadMapLibre(): Promise<MapLibre> {
  loading ??= import('maplibre-gl')
    .then((lib) => {
      lib.setWorkerUrl(workerUrl);
      // One worker is plenty for a few tiles of one small map, and keeps the panel's memory down.
      lib.setWorkerCount(1);
      lib.addProtocol('jsmap', async (params, abort) => {
        const aborted = () => new DOMException('aborted', 'AbortError');
        // A tile MapLibre no longer wants (panned away, map removed) never reaches IPC.
        if (abort.signal.aborted) throw aborted();
        const bytes = await weatherMapResource(toResourceUrl(params.url));
        if (abort.signal.aborted) throw aborted();
        const buffer = bytes instanceof Uint8Array ? bytes.slice().buffer : bytes;
        if (params.type === 'json') return { data: JSON.parse(new TextDecoder().decode(buffer)) };
        if (params.type === 'string') return { data: new TextDecoder().decode(buffer) };
        if (params.type === 'image' && buffer.byteLength === 0) throw new Error('no radar tile');
        return { data: buffer };
      });
      library = lib;
      return lib;
    })
    .catch((error: unknown) => {
      loading = null;
      throw error;
    });
  return loading;
}

const layerId = (frame: RadarFrameRef) => `rv-${frame.time}`;
const clampZoom = (zoom: number) => Math.min(RADAR_MAX_ZOOM, Math.max(RADAR_MIN_ZOOM, zoom));

/**
 * A radar map in `container` (call `loadMapLibre()` first). Throws when the map cannot start (no WebGL). The canvas is not
 * a tab stop and is hidden from assistive tech: the caller's wrapper is the one focusable map widget and handles the keys.
 */
export function createRadarMap(container: HTMLElement, options: RadarMapOptions): RadarMapHandle {
  const lib = library;
  if (!lib) throw new Error('maplibre-gl is not loaded');
  let city = options.city;
  const animate = !options.reducedMotion;
  const map: LibMap = new lib.Map({
    container,
    style: buildRadarStyle(options.lang),
    center: [city.longitude, city.latitude],
    zoom: RADAR_HOME_ZOOM,
    minZoom: RADAR_MIN_ZOOM,
    maxZoom: RADAR_MAX_ZOOM,
    dragRotate: false,
    pitchWithRotate: false,
    maxPitch: 0,
    touchPitch: false,
    boxZoom: false,
    keyboard: false,
    doubleClickZoom: true,
    attributionControl: false,
    maplibreLogo: false,
    maxTileCacheSize: 64,
    fadeDuration: animate ? 300 : 0,
    reduceMotion: options.reducedMotion,
    validateStyle: false,
    localIdeographFontFamily: localIdeographFont(options.lang),
    locale: { 'Map.Title': '' }
  });
  map.touchZoomRotate.disableRotation();
  // Tile, glyph and radar failures are expected offline: the map keeps what it has and the card reports nothing extra.
  map.on('error', () => {});

  const canvas = map.getCanvas();
  canvas.tabIndex = -1;
  canvas.setAttribute('aria-hidden', 'true');
  canvas.removeAttribute('role');
  canvas.removeAttribute('aria-label');
  const contextLost = () => options.onFail?.();
  canvas.addEventListener('webglcontextlost', contextLost);

  const markerElement = document.createElement('span');
  markerElement.className = 'weather-radar-marker';
  markerElement.setAttribute('aria-hidden', 'true');
  const marker = new lib.Marker({ element: markerElement, anchor: 'center' }).setLngLat([city.longitude, city.latitude]).addTo(map);

  // ---------------------------------------------------------------------------------------------- radar frames
  let styleReady = false;
  let wanted: readonly RadarFrameRef[] = [];
  let present: RadarFrameRef[] = [];
  let shown = -1;
  const firstSymbol = () => map.getStyle().layers.find((layer) => layer.type === 'symbol')?.id;

  const applyOpacity = () => {
    present.forEach((frame, index) => {
      if (map.getLayer(layerId(frame))) map.setPaintProperty(layerId(frame), 'raster-opacity', index === shown ? RADAR_OPACITY : 0);
    });
  };
  const applyFrames = () => {
    if (!styleReady) return;
    const keep = new Set(wanted.map(layerId));
    for (const frame of present) {
      if (keep.has(layerId(frame))) continue;
      if (map.getLayer(layerId(frame))) map.removeLayer(layerId(frame));
      if (map.getSource(layerId(frame))) map.removeSource(layerId(frame));
    }
    const before = firstSymbol();
    for (const frame of wanted) {
      const id = layerId(frame);
      if (map.getSource(id)) continue;
      map.addSource(id, { type: 'raster', tiles: [`jsmap://rv/${frame.id}/{z}/{x}/{y}`], tileSize: 256, maxzoom: RADAR_TILE_MAXZOOM });
      map.addLayer({
        id,
        type: 'raster',
        source: id,
        paint: {
          'raster-opacity': 0,
          'raster-opacity-transition': { duration: 0, delay: 0 },
          'raster-fade-duration': 0,
          'raster-resampling': 'linear'
        }
      }, before);
    }
    present = [...wanted];
    applyOpacity();
  };
  map.once('style.load', () => {
    styleReady = true;
    applyFrames();
  });

  // ---------------------------------------------------------------------------------------------- view
  const listeners = new Set<(view: RadarViewState) => void>();
  /** The zoom an eased move is heading for (null at rest): a second step during the ease builds on it, not on the midpoint. */
  let zoomTarget: number | null = null;
  const viewState = (): RadarViewState => {
    const zoom = map.getZoom();
    const point = map.project([city.longitude, city.latitude]);
    const atHome = Math.abs(zoom - RADAR_HOME_ZOOM) < 0.01
      && Math.abs(point.x - canvas.clientWidth / 2) < 1.5 && Math.abs(point.y - canvas.clientHeight / 2) < 1.5;
    return { zoom, targetZoom: zoomTarget ?? zoom, atHome };
  };
  const notify = () => {
    if (!listeners.size) return;
    const view = viewState();
    for (const listener of listeners) listener(view);
  };
  map.on('move', notify);
  map.on('moveend', () => {
    zoomTarget = null;
    notify();
  });
  map.on('resize', notify);

  const home = () => ({ center: [city.longitude, city.latitude] as [number, number], zoom: RADAR_HOME_ZOOM });
  const move = (camera: { center?: [number, number]; zoom?: number }) => {
    if (animate) {
      map.easeTo({ ...camera, duration: EASE_MS });
      // easeTo stops a running ease first (its moveend fires synchronously), so the new target is set after it.
      if (camera.zoom !== undefined) {
        zoomTarget = camera.zoom;
        notify();
      }
    } else {
      map.jumpTo(camera);
    }
  };

  let destroyed = false;
  return {
    setCity(next) {
      city = next;
      marker.setLngLat([city.longitude, city.latitude]);
      map.stop();
      map.jumpTo(home());
      notify();
    },
    setFrames(frames) {
      wanted = frames;
      if (shown >= frames.length) shown = frames.length - 1;
      applyFrames();
    },
    showFrame(index) {
      shown = index;
      if (styleReady) applyOpacity();
    },
    zoomBy(step) {
      // Whole steps from where the view is: 10.5 zooms in to 11, 4.5 out to 4.
      const current = zoomTarget ?? map.getZoom();
      const zoom = clampZoom(step > 0 ? Math.floor(current + 1e-6) + step : Math.ceil(current - 1e-6) + step);
      if (zoom !== map.getZoom()) move({ zoom });
    },
    panBy(dx, dy) {
      map.panBy([dx, dy], { duration: animate ? EASE_MS : 0 });
    },
    recenter() {
      map.stop();
      move(home());
    },
    onView(listener) {
      listeners.add(listener);
      listener(viewState());
      return () => listeners.delete(listener);
    },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      listeners.clear();
      canvas.removeEventListener('webglcontextlost', contextLost);
      marker.remove();
      map.remove();
    }
  };
}
