
export type WorkspacePinKind = 'folder' | 'file';
export type WorkspaceEnvValueSource = 'literal' | 'inherited' | 'prompt';
export type WorkspaceStartupMode = 'manualOnly' | 'suggestOnly';

export interface WorkspaceToolDefaults {
  terminal?: string | null;
  editor?: string | null;
  shell?: string | null;
}

export interface WorkspacePin {
  id: string;
  label: string;
  path: string;
  kind: WorkspacePinKind;
}

export interface WorkspaceEnvDeclaration {
  name: string;
  value?: string | null;
  valueSource: WorkspaceEnvValueSource;
}

export interface WorkspaceTaskDeclaration {
  id: string;
  name: string;
  command: string;
  args: string[];
  cwd?: string | null;
  env: WorkspaceEnvDeclaration[];
  exposeInSearch: boolean;
  pinned: boolean;
}

export interface WorkspaceStartupCommand {
  id: string;
  label: string;
  command: string;
  args: string[];
  cwd?: string | null;
  env: WorkspaceEnvDeclaration[];
}

export interface WorkspaceStartupSafety {
  mode: WorkspaceStartupMode;
  taskIds: string[];
  commands: WorkspaceStartupCommand[];
  env: WorkspaceEnvDeclaration[];
}

export interface WorkspaceRestorationReservation {
  status: 'reserved-not-implemented';
}

export interface WorkspaceProfile {
  id: string;
  name: string;
  rootPath: string;
  aliases: string[];
  pins: WorkspacePin[];
  toolDefaults: WorkspaceToolDefaults;
  tasks: WorkspaceTaskDeclaration[];
  startup: WorkspaceStartupSafety;
  restoration: WorkspaceRestorationReservation;
}
