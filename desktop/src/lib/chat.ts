// A chat, and what the app keeps about it.

import type { LineNote, TextFile } from './attach';
import type { Branch } from './branches';
import type { ModelSettings } from './models';
import type { AppSettings, PermissionMode } from './settings';
import { Transcript } from './transcript';

export interface Project {
  path: string;
  name: string;
  /** The user's trust decision: true lets the agent run commands here;
   * false is "not now"; absent means not asked yet. */
  trusted?: boolean;
}

export interface SessionRow {
  session_id: string;
  /** Its first message; none for a session nobody has written in. */
  title?: string | null;
  status: string;
  event_count: number;
  started_at_ms: number;
  updated_at_ms: number;
  session_dir: string;
}

export interface SessionMeta {
  title?: string;
  project?: string;
  pinned?: boolean;
  deleted?: boolean;
  /** The chat's model settings, kept for when it is opened again. */
  modelSettings?: ModelSettings;
  renamed?: boolean;
  /** Started by a scheduled task. */
  scheduled?: boolean;
  /** Set on an edited version of another chat; see `branches.ts`. */
  branch?: Branch;
  /** On the first version: the one the list shows. */
  shown?: string;
  /** A question asked on the side of this chat. */
  side?: string;
  /** Never listed, and deleted once it is left. */
  temporary?: boolean;
  /** Out of the list, but kept. */
  archived?: boolean;
  /** Finished or stopped for an answer while another chat was open. */
  unread?: boolean;
}

export interface Approval {
  id: number;
  tool: string;
  summary: string;
  /** The call's own arguments. */
  args?: Record<string, unknown>;
}

/** A command or helper that goes on in the background (`session/jobs`). */
export interface Job {
  id: string;
  tool: string;
  summary: string;
  seconds: number;
}

export interface QuestionOption {
  label: string;
  description?: string;
}
export interface Question {
  id: number;
  questions: { question: string; header?: string; options: QuestionOption[]; multiSelect?: boolean }[];
}

export interface Attachment {
  name: string;
  dataUrl: string;
}

export class Chat {
  sessionId: string | null = null;
  transcript = new Transcript();
  live = false;
  busy = false;
  loading = false;
  approvals: Approval[] = [];
  /** Tools the user allowed for the rest of this chat. */
  allowed = new Set<string>();
  questions: Question[] = [];
  /** What it left running in the background. */
  jobs: Job[] = [];
  queue: { text: string; images: Attachment[] }[] = [];
  optimistic: { text: string; images: Attachment[] } | null = null;
  model: string;
  modelSettings: ModelSettings;
  plan: boolean;
  mode: PermissionMode;
  draft = '';
  /** Make a worktree for it when it starts. */
  worktree = false;
  /** Not kept: deleted when another chat is opened, or at the next start. */
  temporary = false;
  /** Comments on changes, sent with the next message. */
  notes: LineNote[] = [];
  /** Text another part of the app adds to the next message; the composer takes it. */
  attach: TextFile | null = null;
  /** The address in the preview pane; empty: the last one the chat mentioned. */
  preview = '';
  /** The open side chat, by its session. */
  side: string | null = null;
  /** In a side chat: where its own messages start; the ones before are the chat's. */
  from = 0;
  /** Set for a chat a scheduled task started: the task's name. */
  scheduled?: string;
  onStarted?: (sessionId: string) => void;
  constructor(
    readonly key: string,
    public project: string,
    s: AppSettings,
  ) {
    this.model = s.lastModel || s.defaultModel;
    this.modelSettings = s.tuning[this.model] ?? {};
    this.plan = s.planByDefault;
    this.mode = s.permissionMode;
  }
}
