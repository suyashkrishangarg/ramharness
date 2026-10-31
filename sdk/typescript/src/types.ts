// Auto-generated from schema/ram-protocol.schema.json. DO NOT EDIT DIRECTLY.

export const PROTOCOL_NAME = "ramya-engine";
export const SCHEMA_VERSION = {"major": 1, "minor": 1};

export type RequestId = number | string;

export interface JsonRpcRequest {
  jsonrpc: '2.0';
  id: RequestId;
  method: string;
  params?: Record<string, unknown>;
}

export interface JsonRpcResponse<T = unknown> {
  jsonrpc: '2.0';
  id: RequestId;
  result?: T;
  error?: ErrorObject;
}

export interface JsonRpcNotification {
  jsonrpc: '2.0';
  method: string;
  params?: Record<string, unknown>;
}

export interface ErrorObject {
  code: number;
  message: string;
  data?: Record<string, unknown>;
}

export interface Capabilities {
  event_streaming: boolean;
  durable_event_log: boolean;
  blob_storage: boolean;
  interrupted_tool_marking: boolean;
}

export interface PingResult {
  pong: true;
  protocol: string;
  version: string;
  timestamp_ms: number;
}

export interface ApprovalRequest {
  session_id: string;
  approval_id: number;
  tool: string;
  summary: string;
  arguments: Record<string, unknown>;
  timeout_secs: number;
}

export interface ApprovalResolution {
  approval_id: number;
  resolved: boolean;
  outcome: {
    status: 'approved' | 'denied' | 'timed_out' | 'cancelled';
    arguments?: Record<string, unknown>;
    reason?: string;
    client?: string;
  };
}

export const ERROR_CODES = {
  /** the request was not valid JSON */
  PARSE_ERROR: -32700,
  /** the JSON value was not a valid request object */
  INVALID_REQUEST: -32600,
  /** the requested method is not implemented */
  METHOD_NOT_FOUND: -32601,
  /** the method parameters are missing or malformed */
  INVALID_PARAMS: -32602,
  /** the engine failed while handling the request */
  INTERNAL_ERROR: -32603,
  /** the engine is starting, stopping or has crashed */
  ENGINE_UNAVAILABLE: -32001,
  /** the policy engine denied the requested operation */
  POLICY_DENIED: -32002,
  /** the operation was cancelled by the caller */
  CANCELLED: -32003,
  /** the named session does not exist */
  SESSION_NOT_FOUND: -32004,
  /** the configured model provider cannot run */
  PROVIDER_UNAVAILABLE: -32005,
  /** missing or invalid authorization credentials */
  UNAUTHORIZED: -32006,
  /** the approval has already been resolved or timed out */
  ALREADY_RESOLVED: -32007,
} as const;
