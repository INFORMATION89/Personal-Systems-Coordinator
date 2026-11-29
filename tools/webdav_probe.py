#!/usr/bin/env python3
"""Probe Nextcloud WebDAV semantics for PSC's A3 architecture experiment.

Uses only Python's standard library. Configuration:
  WEBDAV_SERVER_URL              Nextcloud origin, e.g. http://127.0.0.1:8080
  WEBDAV_USERNAME                Dedicated test account
  WEBDAV_PASSWORD                Dedicated test account password
  WEBDAV_STARTUP_TIMEOUT_SECONDS (default: 420)
  WEBDAV_REQUEST_TIMEOUT_SECONDS (default: 20)
  WEBDAV_POLL_INTERVAL_SECONDS   (default: 5)

Uses a unique temporary folder and deletes it after the probe. Credentials are
never printed. HTTP is accepted only for localhost; remote servers require HTTPS.
"""

from __future__ import annotations

import base64
import json
import os
import sys
import time
import uuid
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET


DAV = "{DAV:}"
PROPFIND_XML = (
    '<?xml version="1.0" encoding="utf-8"?>'
    '<d:propfind xmlns:d="DAV:"><d:prop>'
    "<d:getetag/><d:resourcetype/>"
    "</d:prop></d:propfind>"
).encode("utf-8")


class ProbeError(RuntimeError):
    pass


class WebDavProbe:
    def __init__(self) -> None:
        self.server = self.required("WEBDAV_SERVER_URL").rstrip("/")
        self.username = self.required("WEBDAV_USERNAME")
        password = self.required("WEBDAV_PASSWORD")
        self.startup_timeout = self.number("WEBDAV_STARTUP_TIMEOUT_SECONDS", 420)
        self.request_timeout = self.number("WEBDAV_REQUEST_TIMEOUT_SECONDS", 20)
        self.poll_interval = self.number("WEBDAV_POLL_INTERVAL_SECONDS", 5)

        parsed = urllib.parse.urlsplit(self.server)
        if parsed.scheme not in {"http", "https"} or not parsed.netloc:
            raise ProbeError("WEBDAV_SERVER_URL must be an absolute HTTP(S) URL.")
        if parsed.username or parsed.password:
            raise ProbeError("Do not place credentials in WEBDAV_SERVER_URL.")
        if parsed.scheme == "http" and parsed.hostname not in {
            "localhost", "127.0.0.1", "::1"
        }:
            raise ProbeError("Remote WebDAV servers must use HTTPS.")

        user = urllib.parse.quote(self.username, safe="")
        self.files_url = f"{self.server}/remote.php/dav/files/{user}/"
        token = base64.b64encode(
            f"{self.username}:{password}".encode("utf-8")
        ).decode("ascii")
        self.auth_header = f"Basic {token}"
        self.root = f"psc-webdav-probe-{uuid.uuid4().hex}"
        self.checks: list[dict[str, str]] = []
        self.version: str | None = None

    @staticmethod
    def required(name: str) -> str:
        value = os.environ.get(name, "").strip()
        if not value:
            raise ProbeError(f"Missing required environment variable: {name}")
        return value

    @staticmethod
    def number(name: str, default: float) -> float:
        try:
            value = float(os.environ.get(name, str(default)))
        except ValueError as exc:
            raise ProbeError(f"{name} must be a positive number.") from exc
        if value <= 0:
            raise ProbeError(f"{name} must be a positive number.")
        return value

    def url(self, path: str = "") -> str:
        encoded = urllib.parse.quote(path.strip("/"), safe="/")
        trailing_slash = "/" if path.endswith("/") else ""
        return self.files_url + encoded + trailing_slash

    def request(
        self,
        method: str,
        url: str,
        *,
        headers: dict[str, str] | None = None,
        body: bytes | None = None,
        authenticated: bool = True,
    ) -> tuple[int, dict[str, str], bytes]:
        request_headers = {"User-Agent": "PSC-WebDAV-Probe/1.0"}
        if authenticated:
            request_headers["Authorization"] = self.auth_header
        if headers:
            request_headers.update(headers)
        request = urllib.request.Request(
            url, data=body, headers=request_headers, method=method
        )
        try:
            with urllib.request.urlopen(
                request, timeout=self.request_timeout
            ) as response:
                return response.status, dict(response.headers.items()), response.read()
        except urllib.error.HTTPError as response:
            return response.code, dict(response.headers.items()), response.read()
        except (urllib.error.URLError, TimeoutError, OSError) as exc:
            raise ProbeError(f"{method} failed before an HTTP response: {exc}") from exc

    def wait_ready(self) -> None:
        deadline = time.monotonic() + self.startup_timeout
        status_url = f"{self.server}/status.php"
        last_state = "no response"
        while time.monotonic() < deadline:
            try:
                status, _, body = self.request(
                    "GET", status_url, authenticated=False
                )
                if status == 200:
                    try:
                        payload = json.loads(body.decode("utf-8"))
                    except (UnicodeDecodeError, json.JSONDecodeError):
                        payload = {}
                    if payload.get("installed") is True:
                        self.version = str(payload.get("version") or "") or None
                        suffix = f" (version {self.version})" if self.version else ""
                        print(f"Nextcloud ready{suffix}")
                        return
                    last_state = "installation has not completed"
                else:
                    last_state = f"HTTP {status}"
            except ProbeError as exc:
                last_state = str(exc)
            time.sleep(self.poll_interval)
        raise ProbeError(
            f"Nextcloud did not become ready in {self.startup_timeout:g}s "
            f"(last state: {last_state})."
        )

    def check(self, name: str, passed: bool, actual: str, expected: str) -> None:
        result = "passed" if passed else "failed"
        self.checks.append(
            {"name": name, "result": result, "actual": actual, "expected": expected}
        )
        print(f"{'PASS' if passed else 'FAIL'}: {name}: {actual} (expected {expected})")

    def require(self, name: str, status: int, allowed: set[int]) -> None:
        self.check(name, status in allowed, f"HTTP {status}", str(sorted(allowed)))
        if status not in allowed:
            raise ProbeError(f"{name} failed; stopping dependent checks.")

    def propfind(self, path: str) -> tuple[int, str | None]:
        status, _, body = self.request(
            "PROPFIND",
            self.url(path),
            headers={
                "Depth": "0",
                "Content-Type": "application/xml; charset=utf-8",
            },
            body=PROPFIND_XML,
        )
        etag = None
        if status == 207:
            try:
                document = ET.fromstring(body)
            except ET.ParseError as exc:
                raise ProbeError("PROPFIND response was not valid XML.") from exc
            for propstat in document.iter(f"{DAV}propstat"):
                prop_status = propstat.findtext(f"{DAV}status", default="")
                if " 200 " not in f" {prop_status} ":
                    continue
                properties = propstat.find(f"{DAV}prop")
                if properties is not None:
                    node = properties.find(f"{DAV}getetag")
                    if node is not None and node.text:
                        etag = node.text.strip()
                        break
        return status, etag

    def put(self, path: str, data: bytes, etag: str | None = None) -> int:
        headers = {"Content-Type": "application/octet-stream"}
        if etag is not None:
            headers["If-Match"] = etag
        return self.request("PUT", self.url(path), headers=headers, body=data)[0]

    def get(self, path: str) -> tuple[int, bytes]:
        status, _, body = self.request("GET", self.url(path))
        return status, body

    def run(self) -> int:
        self.wait_ready()

        status, _, _ = self.request(
            "PROPFIND",
            self.files_url,
            headers={
                "Depth": "0",
                "Content-Type": "application/xml; charset=utf-8",
            },
            body=PROPFIND_XML,
            authenticated=False,
        )
        self.require("Unauthenticated request is rejected", status, {401})

        missing_status, _ = self.get(f"{self.root}/missing.txt")
        self.check("Missing resource returns 404", missing_status == 404,
                   f"HTTP {missing_status}", "HTTP 404")

        self.require(
            "MKCOL creates a collection",
            self.request("MKCOL", self.url(self.root + "/"))[0],
            {201},
        )

        try:
            missing_parent_status = self.request(
                "MKCOL", self.url(f"{self.root}/missing-parent/child/")
            )[0]
            self.check(
                "MKCOL with a missing parent returns 409",
                missing_parent_status == 409,
                f"HTTP {missing_parent_status}",
                "HTTP 409",
            )

            folder_status_before, folder_etag_before = self.propfind(self.root + "/")
            self.require("PROPFIND collection returns 207", folder_status_before, {207})
            self.check(
                "Collection exposes a strong ETag",
                bool(folder_etag_before) and not folder_etag_before.startswith("W/"),
                repr(folder_etag_before),
                "non-empty strong ETag",
            )

            file_path = f"{self.root}/etag-child.txt"
            first_content = b"PSC WebDAV probe: initial child content\n"
            self.require("PUT creates a file", self.put(file_path, first_content), {201, 204})

            folder_status_after, folder_etag_after = self.propfind(self.root + "/")
            self.require("PROPFIND collection after child creation returns 207",
                         folder_status_after, {207})
            self.check(
                "Collection ETag changes when a child is created",
                bool(folder_etag_before and folder_etag_after
                     and folder_etag_before != folder_etag_after),
                f"before={folder_etag_before!r}; after={folder_etag_after!r}",
                "different ETags",
            )

            file_status, file_etag = self.propfind(file_path)
            self.require("PROPFIND file returns 207", file_status, {207})
            if not file_etag:
                raise ProbeError("The file did not expose DAV:getetag.")

            newer_content = b"PSC WebDAV probe: accepted conditional update\n"
            accepted = self.put(file_path, newer_content, etag=file_etag)
            self.require("If-Match accepts the current ETag", accepted, {200, 204})

            folder_status_updated, folder_etag_updated = self.propfind(self.root + "/")
            self.require("PROPFIND collection after child update returns 207",
                         folder_status_updated, {207})
            self.check(
                "Collection ETag changes when child content is updated",
                bool(folder_etag_after and folder_etag_updated
                     and folder_etag_after != folder_etag_updated),
                f"before={folder_etag_after!r}; after={folder_etag_updated!r}",
                "different ETags",
            )

            stale = self.put(
                file_path,
                b"PSC WebDAV probe: stale writer must be rejected\n",
                etag=file_etag,
            )
            self.check("Stale If-Match returns 412", stale == 412,
                       f"HTTP {stale}", "HTTP 412")
            current_status, current_body = self.get(file_path)
            preserved = current_status == 200 and current_body == newer_content
            self.check("Stale write does not overwrite newer content", preserved,
                       f"GET HTTP {current_status}; preserved={preserved}", "content unchanged")

            source = f"{self.root}/move-source.txt"
            destination = f"{self.root}/move-destination.txt"
            moved = b"PSC WebDAV probe: move payload\n"
            self.require("PUT creates MOVE source", self.put(source, moved), {201, 204})
            self.require("PUT creates MOVE destination",
                         self.put(destination, b"existing destination\n"), {201, 204})

            denied_move = self.request(
                "MOVE",
                self.url(source),
                headers={"Destination": self.url(destination), "Overwrite": "F"},
            )[0]
            self.check("MOVE Overwrite F collision returns 412", denied_move == 412,
                       f"HTTP {denied_move}", "HTTP 412")

            source_after, source_body = self.get(source)
            destination_after, destination_body = self.get(destination)
            unchanged = (
                source_after == 200 and source_body == moved
                and destination_after == 200
                and destination_body == b"existing destination\n"
            )
            self.check("Rejected MOVE preserves both resources", unchanged,
                       f"source HTTP {source_after}; destination HTTP {destination_after}",
                       "both original resources unchanged")

            target = f"{self.root}/moved-file.txt"
            successful_move = self.request(
                "MOVE",
                self.url(source),
                headers={"Destination": self.url(target), "Overwrite": "F"},
            )[0]
            self.check("MOVE to an absent destination succeeds",
                       successful_move in {201, 204},
                       f"HTTP {successful_move}", "HTTP 201 or 204")
            source_final, _ = self.get(source)
            target_final, target_body = self.get(target)
            transferred = source_final == 404 and target_final == 200 and target_body == moved
            self.check("MOVE transfers content and removes source", transferred,
                       f"source HTTP {source_final}; destination HTTP {target_final}",
                       "source 404; destination 200 with original content")
        finally:
            cleanup_status = self.request(
                "DELETE", self.url(self.root + "/")
            )[0]
            if cleanup_status not in {204, 404}:
                print(f"WARNING: temporary folder cleanup returned HTTP {cleanup_status}")

        failures = sum(item["result"] == "failed" for item in self.checks)
        summary = {
            "nextcloud_version": self.version,
            "passed": len(self.checks) - failures,
            "failed": failures,
            "checks": self.checks,
        }
        print("WEBDAV_PROBE_SUMMARY=" + json.dumps(summary, sort_keys=True))

        summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary_path:
            with open(summary_path, "a", encoding="utf-8") as output:
                output.write("## WebDAV probe results\n\n")
                output.write(
                    f"Nextcloud version: {self.version or 'unknown'}  \n"
                    f"Passed: **{len(self.checks) - failures}**  \n"
                    f"Failed: **{failures}**\n\n"
                )
                output.write("| Check | Result | Actual | Expected |\n|---|---|---|---|\n")
                for item in self.checks:
                    actual = item["actual"].replace("|", "\\|")
                    expected = item["expected"].replace("|", "\\|")
                    output.write(
                        f"| {item['name']} | {item['result']} | {actual} | {expected} |\n"
                    )
        return 1 if failures else 0


def main() -> int:
    try:
        return WebDavProbe().run()
    except ProbeError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
