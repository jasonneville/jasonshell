import type { Component } from 'svelte';
import type { ShellSurface } from './shellSurface';

/** Every surface is mounted without props; each reads its own state. */
export type SurfaceComponent = Component;

type SurfaceComponentModule = {
  default: SurfaceComponent;
};

type LoadableShellSurface = Exclude<ShellSurface, 'unknown'>;

export type SurfaceComponentLoader = () => Promise<SurfaceComponentModule>;

export const surfaceComponentLoaders: Record<LoadableShellSurface, SurfaceComponentLoader> = {
  'snip-overlay': () => import('../components/SnipOverlaySurface.svelte'),
  'snip-preview': () => import('../components/SnipPreviewSurface.svelte'),
  'top-bar': () => import('../components/TopBar.svelte'),
  'bottom-bar': () => import('../components/BottomBar.svelte'),
  'secondary-bar': () => import('../components/SecondaryBarSurface.svelte'),
  'task-gallery': () => import('../components/TaskGallerySurface.svelte'),
  'task-preview': () => import('../components/TaskPreviewSurface.svelte'),
  'search-panel': () => import('../components/SearchPanelSurface.svelte'),
  'stack-popup': () => import('../components/StackPopupSurface.svelte'),
  'process-manager': () => import('../components/ProcessManagerSurface.svelte'),
  'quick-launch-panel': () => import('../components/QuickLaunchPanelSurface.svelte'),
  'settings-panel': () => import('../components/SettingsPanelSurface.svelte'),
  'tray-panel': () => import('../components/TrayPanelSurface.svelte'),
  'terminal-panel': () => import('../components/TerminalPanelSurface.svelte'),
  'command-panel': () => import('../components/CommandPanelSurface.svelte'),
  'quick-command-notification': () => import('../components/QuickCommandNotificationSurface.svelte'),
  'audio-panel': () => import('../components/AudioPanelSurface.svelte'),
  'speech-history-panel': () => import('../components/SpeechHistoryPanelSurface.svelte'),
  'calendar-panel': () => import('../components/CalendarPanelSurface.svelte'),
  'notification-center': () => import('../components/NotificationCenterSurface.svelte'),
  'island-panel': () => import('../components/IslandPanelSurface.svelte'),
  'network-card': () => import('../components/NetworkCardSurface.svelte'),
  'speech-indicator': () => import('../components/SpeechIndicatorSurface.svelte'),
  'context-menu-overlay': () => import('../components/ContextMenuOverlaySurface.svelte')
};

export function loadSurfaceComponent(surface: ShellSurface): Promise<SurfaceComponentModule> | null {
  if (surface === 'unknown') {
    return null;
  }

  return surfaceComponentLoaders[surface]();
}
