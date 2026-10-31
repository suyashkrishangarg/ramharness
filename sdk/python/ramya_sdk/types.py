# Auto-generated from schema/ram-protocol.schema.json. DO NOT EDIT DIRECTLY.
from __future__ import annotations
from typing import Any, Dict, Literal, Optional, Union
from dataclasses import dataclass

PROTOCOL_NAME = "ramya-engine"
SCHEMA_VERSION = {"major": 1, "minor": 1}

RequestId = Union[int, str]

@dataclass
class ErrorObject:
    code: int
    message: str
    data: Optional[Dict[str, Any]] = None

@dataclass
class Capabilities:
    event_streaming: bool = True
    durable_event_log: bool = True
    blob_storage: bool = True
    interrupted_tool_marking: bool = True

@dataclass
class PingResult:
    pong: bool
    protocol: str
    version: str
    timestamp_ms: int

@dataclass
class ApprovalRequest:
    session_id: str
    approval_id: int
    tool: str
    summary: str
    arguments: Dict[str, Any]
    timeout_secs: int

@dataclass
class ApprovalOutcome:
    status: Literal['approved', 'denied', 'timed_out', 'cancelled']
    arguments: Optional[Dict[str, Any]] = None
    reason: Optional[str] = None
    client: Optional[str] = None

class ErrorCodes:
    # the request was not valid JSON
    PARSE_ERROR = -32700
    # the JSON value was not a valid request object
    INVALID_REQUEST = -32600
    # the requested method is not implemented
    METHOD_NOT_FOUND = -32601
    # the method parameters are missing or malformed
    INVALID_PARAMS = -32602
    # the engine failed while handling the request
    INTERNAL_ERROR = -32603
    # the engine is starting, stopping or has crashed
    ENGINE_UNAVAILABLE = -32001
    # the policy engine denied the requested operation
    POLICY_DENIED = -32002
    # the operation was cancelled by the caller
    CANCELLED = -32003
    # the named session does not exist
    SESSION_NOT_FOUND = -32004
    # the configured model provider cannot run
    PROVIDER_UNAVAILABLE = -32005
    # missing or invalid authorization credentials
    UNAUTHORIZED = -32006
    # the approval has already been resolved or timed out
    ALREADY_RESOLVED = -32007
