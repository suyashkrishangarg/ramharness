import {
  ApprovalRequest,
  ApprovalResolution,
  ERROR_CODES,
  JsonRpcNotification,
  JsonRpcRequest,
  JsonRpcResponse,
  PingResult,
} from './types';

export interface ClientOptions {
  url: string; // http://..., ws://..., or tcp://...
  authToken?: string;
  clientId?: string;
}

export type NotificationHandler = (notification: JsonRpcNotification) => void;

/**
 * Headless client for interacting with ramharness.
 */
export class RamharnessClient {
  private url: string;
  private authToken?: string;
  private clientId: string;
  private reqId = 1;
  private listeners: Set<NotificationHandler> = new Set();

  constructor(options: ClientOptions) {
    this.url = options.url.replace(/\/$/, '');
    this.authToken = options.authToken;
    this.clientId = options.clientId || `ts-client-${Math.random().toString(36).substring(2, 9)}`;
  }

  /**
   * Health probe / Ping against the server.
   */
  async ping(): Promise<PingResult> {
    const res = await this.rpc<PingResult>('ping');
    return res;
  }

  /**
   * Attach to a running session to receive broadcasted events and approvals.
   */
  async attach(sessionId: string): Promise<{ session_id: string; attached: boolean }> {
    return this.rpc<{ session_id: string; attached: boolean }>('session/attach', {
      session_id: sessionId,
      client_id: this.clientId,
    });
  }

  /**
   * Submit a prompt into a session.
   */
  async prompt(sessionId: string, promptText: string): Promise<Record<string, unknown>> {
    return this.rpc<Record<string, unknown>>('session/prompt', {
      session_id: sessionId,
      prompt: promptText,
    });
  }

  /**
   * Resolve an approval request (approve or deny).
   */
  async resolveApproval(
    approvalId: number,
    decision: 'approve' | 'deny',
    args?: { arguments?: Record<string, unknown>; reason?: string }
  ): Promise<ApprovalResolution> {
    return this.rpc<ApprovalResolution>('approval/resolve', {
      approval_id: approvalId,
      decision,
      arguments: args?.arguments,
      reason: args?.reason,
    });
  }

  /**
   * Generic JSON-RPC 2.0 caller over HTTP.
   */
  private async rpc<T>(method: string, params?: Record<string, unknown>): Promise<T> {
    const id = this.reqId++;
    const reqBody: JsonRpcRequest = {
      jsonrpc: '2.0',
      id,
      method,
      params,
    };

    const headers: Record<string, string> = {
      'Content-Type': 'application/json',
    };
    if (this.authToken) {
      headers['Authorization'] = `Bearer ${this.authToken}`;
    }

    const res = await fetch(`${this.url}/rpc`, {
      method: 'POST',
      headers,
      body: JSON.stringify(reqBody),
    });

    if (res.status === 401) {
      throw new Error(`Unauthorized (code: ${ERROR_CODES.UNAUTHORIZED})`);
    }

    if (!res.ok) {
      throw new Error(`HTTP ${res.status}: ${res.statusText}`);
    }

    const json = (await res.json()) as JsonRpcResponse<T>;
    if (json.error) {
      throw new Error(`[${json.error.code}] ${json.error.message}`);
    }

    return json.result as T;
  }

  /**
   * Subscribe to server notifications.
   */
  onNotification(handler: NotificationHandler): () => void {
    this.listeners.add(handler);
    return () => this.listeners.delete(handler);
  }
}

