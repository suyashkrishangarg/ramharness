import json
import uuid
from typing import Any, Dict, Optional
import urllib.request
import urllib.error

from .types import ErrorCodes, PingResult, ApprovalOutcome


class RamharnessClient:
    """
    Python client for interacting with ramharness over HTTP and WebSockets.
    """

    def __init__(self, url: str, auth_token: Optional[str] = None, client_id: Optional[str] = None):
        self.url = url.rstrip("/")
        self.auth_token = auth_token
        self.client_id = client_id or f"py-client-{uuid.uuid4().hex[:8]}"
        self._req_id = 1

    def ping(self) -> PingResult:
        """Health check / ping probe."""
        res = self._rpc("ping")
        return PingResult(
            pong=res.get("pong", False),
            protocol=res.get("protocol", ""),
            version=res.get("version", ""),
            timestamp_ms=res.get("timestamp_ms", 0),
        )

    def attach(self, session_id: str) -> Dict[str, Any]:
        """Attach to a live session."""
        return self._rpc("session/attach", {"session_id": session_id, "client_id": self.client_id})

    def prompt(self, session_id: str, prompt_text: str) -> Dict[str, Any]:
        """Submit a prompt into a session."""
        return self._rpc("session/prompt", {"session_id": session_id, "prompt": prompt_text})

    def resolve_approval(
        self,
        approval_id: int,
        decision: str,
        arguments: Optional[Dict[str, Any]] = None,
        reason: Optional[str] = None,
    ) -> Dict[str, Any]:
        """Resolve an approval request."""
        params: Dict[str, Any] = {
            "approval_id": approval_id,
            "decision": decision,
        }
        if arguments is not None:
            params["arguments"] = arguments
        if reason is not None:
            params["reason"] = reason
        return self._rpc("approval/resolve", params)

    def _rpc(self, method: str, params: Optional[Dict[str, Any]] = None) -> Dict[str, Any]:
        req_id = self._req_id
        self._req_id += 1

        payload = {
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
        }
        if params is not None:
            payload["params"] = params

        data = json.dumps(payload).encode("utf-8")
        req = urllib.request.Request(
            f"{self.url}/rpc",
            data=data,
            headers={"Content-Type": "application/json"},
        )
        if self.auth_token:
            req.add_header("Authorization", f"Bearer {self.auth_token}")

        try:
            with urllib.request.urlopen(req) as resp:
                body = resp.read().decode("utf-8")
                res = json.loads(body)
                if "error" in res:
                    err = res["error"]
                    raise RuntimeError(f"[{err.get('code')}] {err.get('message')}")
                return res.get("result", {})
        except urllib.error.HTTPError as e:
            if e.code == 401:
                raise PermissionError(f"Unauthorized (code: {ErrorCodes.UNAUTHORIZED})")
            raise RuntimeError(f"HTTP {e.code}: {e.reason}")

