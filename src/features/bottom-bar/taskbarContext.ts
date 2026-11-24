import type { TaskContextMenusController } from './taskbarContextMenus.svelte';
import type { TaskGalleryController } from './taskbarGallery.svelte';
import type { TaskbarModel } from './taskbarModel.svelte';
import type { TaskPreviewController } from './taskbarPreview.svelte';
import type { TaskGroupDragController } from './taskGroupDrag.svelte';
import type { TaskStripController } from './taskStrip.svelte';

/** The taskbar controllers a group view needs; built once by BottomBar. */
export type TaskbarContext = {
  model: TaskbarModel;
  strip: TaskStripController;
  preview: TaskPreviewController;
  gallery: TaskGalleryController;
  groupDrag: TaskGroupDragController;
  menus: TaskContextMenusController;
};
