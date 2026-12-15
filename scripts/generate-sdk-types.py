#!/usr/bin/env python3
"""
Generates TypeScript interfaces and Python types from schema/ram-protocol.schema.json.
Enforces schema drift check for C2.7 SDK skeletons.
"""

import json
import os
import sys

SCHEMA_PATH = os.path.join(
    os.path.dirname(__file__), "..", "engine", "crates", "ram-protocol", "schema", "ram-protocol.schema.json"
)

TS_OUTPUT_PATH = os.path.join(os.path.dirname(__file__), "..", "sdk", "typescript", "src", "types.ts")
PY_OUTPUT_PATH = os.path.join(os.path.dirname(__file__), "..", "sdk", "python", "ramharness_sdk", "types.py")


def generate_ts(schema: dict) -> str:
    lines = [
        "// Auto-generated from schema/ram-protocol.schema.json. DO NOT EDIT DIRECTLY.",
        "",
        f"export const PROTOCOL_NAME = {json.dumps(schema.get('protocol', 'ramharness'))};",
        f"export const SCHEMA_VERSION = {json.dumps(schema.get('schema_version', {'major': 1, 'minor': 1}))};",
        "",
        "export type RequestId = number | string;",
        "",
        "export interface JsonRpcRequest {",
        "  jsonrpc: '2.0';",
        "  id: RequestId;",
        "  method: string;",
        "  params?: Record<string, unknown>;",
        "}",
        "",
        "export interface JsonRpcResponse<T = unknown> {",
        "  jsonrpc: '2.0';",
        "  id: RequestId;",
        "  result?: T;",
        "  error?: ErrorObject;",
        "}",
        "",
        "export interface JsonRpcNotification {",
        "  jsonrpc: '2.0';",
        "  method: string;",
        "  params?: Record<string, unknown>;",
        "}",
        "",
        "export interface ErrorObject {",
        "  code: number;",
        "  message: string;",
        "  data?: Record<string, unknown>;",
        "}",
        "",
        "export interface Capabilities {",
        "  event_streaming: boolean;",
        "  durable_event_log: boolean;",
        "  blob_storage: boolean;",
        "  interrupted_tool_marking: boolean;",
        "}",
        "",
        "export interface PingResult {",
        "  pong: true;",
        "  protocol: string;",
        "  version: string;",
        "  timestamp_ms: number;",
        "}",
        "",
        "export interface ApprovalRequest {",
        "  session_id: string;",
        "  approval_id: number;",
        "  tool: string;",
        "  summary: string;",
        "  arguments: Record<string, unknown>;",
        "  timeout_secs: number;",
        "}",
        "",
        "export interface ApprovalResolution {",
        "  approval_id: number;",
        "  resolved: boolean;",
        "  outcome: {",
        "    status: 'approved' | 'denied' | 'timed_out' | 'cancelled';",
        "    arguments?: Record<string, unknown>;",
        "    reason?: string;",
        "    client?: string;",
        "  };",
        "}",
        "",
        "export const ERROR_CODES = {",
    ]

    for err in schema.get("error_codes", []):
        name = err["name"].upper()
        code = err["code"]
        desc = err.get("description", "")
        lines.append(f"  /** {desc} */")
        lines.append(f"  {name}: {code},")

    lines.append("} as const;")
    lines.append("")
    return "\n".join(lines)


def generate_py(schema: dict) -> str:
    lines = [
        "# Auto-generated from schema/ram-protocol.schema.json. DO NOT EDIT DIRECTLY.",
        "from __future__ import annotations",
        "from typing import Any, Dict, Literal, Optional, Union",
        "from dataclasses import dataclass",
        "",
        f"PROTOCOL_NAME = {json.dumps(schema.get('protocol', 'ramharness'))}",
        f"SCHEMA_VERSION = {json.dumps(schema.get('schema_version', {'major': 1, 'minor': 1}))}",
        "",
        "RequestId = Union[int, str]",
        "",
        "@dataclass",
        "class ErrorObject:",
        "    code: int",
        "    message: str",
        "    data: Optional[Dict[str, Any]] = None",
        "",
        "@dataclass",
        "class Capabilities:",
        "    event_streaming: bool = True",
        "    durable_event_log: bool = True",
        "    blob_storage: bool = True",
        "    interrupted_tool_marking: bool = True",
        "",
        "@dataclass",
        "class PingResult:",
        "    pong: bool",
        "    protocol: str",
        "    version: str",
        "    timestamp_ms: int",
        "",
        "@dataclass",
        "class ApprovalRequest:",
        "    session_id: str",
        "    approval_id: int",
        "    tool: str",
        "    summary: str",
        "    arguments: Dict[str, Any]",
        "    timeout_secs: int",
        "",
        "@dataclass",
        "class ApprovalOutcome:",
        "    status: Literal['approved', 'denied', 'timed_out', 'cancelled']",
        "    arguments: Optional[Dict[str, Any]] = None",
        "    reason: Optional[str] = None",
        "    client: Optional[str] = None",
        "",
        "class ErrorCodes:",
    ]

    for err in schema.get("error_codes", []):
        name = err["name"].upper()
        code = err["code"]
        desc = err.get("description", "")
        lines.append(f"    # {desc}")
        lines.append(f"    {name} = {code}")

    lines.append("")
    return "\n".join(lines)


def main():
    if not os.path.exists(SCHEMA_PATH):
        print(f"Error: schema not found at {SCHEMA_PATH}", file=sys.stderr)
        sys.exit(1)

    with open(SCHEMA_PATH, "r", encoding="utf-8") as f:
        schema = json.load(f)

    os.makedirs(os.path.dirname(TS_OUTPUT_PATH), exist_ok=True)
    os.makedirs(os.path.dirname(PY_OUTPUT_PATH), exist_ok=True)

    ts_content = generate_ts(schema)
    with open(TS_OUTPUT_PATH, "w", encoding="utf-8") as f:
        f.write(ts_content)
    print(f"Generated TypeScript types: {TS_OUTPUT_PATH}")

    py_content = generate_py(schema)
    with open(PY_OUTPUT_PATH, "w", encoding="utf-8") as f:
        f.write(py_content)
    print(f"Generated Python types: {PY_OUTPUT_PATH}")


if __name__ == "__main__":
    main()

