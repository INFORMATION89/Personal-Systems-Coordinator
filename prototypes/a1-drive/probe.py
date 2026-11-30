"""Disposable PSC A1/A5 probe. Run with a dedicated Google test account."""
import argparse
import base64
import hashlib
import json
import re
import secrets
import sys
import tempfile
import time
import webbrowser
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import parse_qs, quote, urlencode, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

SCOPE = "https://www.googleapis.com/auth/drive.file"
AUTH = "https://accounts.google.com/o/oauth2/v2/auth"
TOKEN = "https://oauth2.googleapis.com/token"
DRIVE = "https://www.googleapis.com/drive/v3"
UPLOAD = "https://www.googleapis.com/upload/drive/v3"
FOLDER_TYPE = "application/vnd.google-apps.folder"

class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None

def request_with_headers(url, *, token=None, body=None, content_type=None, method=None, extra_headers=None):
    headers = dict(extra_headers or {})
    if token:
        headers["Authorization"] = "Bearer " + token
    if content_type:
        headers["Content-Type"] = content_type
    try:
        with build_opener(NoRedirect()).open(
            Request(url, data=body, headers=headers, method=method), timeout=20
        ) as response:
            return response.status, response.read(), response.headers
    except HTTPError as error:
        with error:
            return error.code, b"", error.headers

def request(url, **kwargs):
    status, body, _ = request_with_headers(url, **kwargs)
    return status, body

def require_json(response, label):
    status, body = response
    if status != 200 and status != 201:
        raise RuntimeError(f"{label}: HTTP {status}")
    return json.loads(body)

def credentials(path):
    data = json.loads(path.expanduser().read_text(encoding="utf-8-sig")).get("installed")
    if not isinstance(data, dict) or not data.get("client_id"):
        raise RuntimeError("Expected a Google Desktop app JSON file.")
    return data

def authorize(client, label):
    verifier = secrets.token_urlsafe(64)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    state = secrets.token_urlsafe(32)
    result = {}

    class Callback(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            target = urlsplit(self.path)
            query = parse_qs(target.query)
            if target.path != "/callback" or query.get("state") != [state]:
                self.send_error(400, "Invalid callback")
                return
            result["code"] = query.get("code", [None])[0]
            message = b"Return to your terminal to continue the PSC test."
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(message)))
            self.end_headers()
            self.wfile.write(message)

    with HTTPServer(("127.0.0.1", 0), Callback) as server:
        server.timeout = 1
        redirect = f"http://127.0.0.1:{server.server_port}/callback"
        params = {
            "client_id": client["client_id"], "redirect_uri": redirect,
            "scope": SCOPE, "response_type": "code", "state": state,
            "code_challenge": challenge, "code_challenge_method": "S256",
            "prompt": "select_account consent", "access_type": "online",
        }
        print(f"Authorize client {label} in your browser using the same dedicated test account.", flush=True)
        if not webbrowser.open(AUTH + "?" + urlencode(params)):
            raise RuntimeError("Could not open the system browser. Run from your desktop session.")
        deadline = time.monotonic() + 180
        while not result and time.monotonic() < deadline:
            server.handle_request()
        if not result.get("code"):
            raise RuntimeError(f"Client {label} sign-in timed out or was declined.")
    form = {
        "client_id": client["client_id"], "code": result["code"],
        "grant_type": "authorization_code", "redirect_uri": redirect,
        "code_verifier": verifier,
    }
    if client.get("client_secret"):
        form["client_secret"] = client["client_secret"]
    token = require_json(request(TOKEN, body=urlencode(form).encode(),
                                content_type="application/x-www-form-urlencoded"),
                         f"Client {label} token exchange")
    if set(token.get("scope", "").split()) != {SCOPE} or not token.get("access_token"):
        raise RuntimeError(f"Client {label} did not receive only the required Drive scope.")
    return token["access_token"]

def account(token):
    result = require_json(request(DRIVE + "/about?" + urlencode({"fields": "user(permissionId)"}),
                                  token=token), "Verify test account identity")
    return result.get("user", {}).get("permissionId")

def list_file(token, folder_id, filename):
    query = f"trashed = false and '{folder_id}' in parents and name = '{filename}'"
    ids = set()
    params = {"q": query, "fields": "nextPageToken,files(id)", "spaces": "drive"}
    while True:
        data = require_json(request(DRIVE + "/files?" + urlencode(params), token=token), "List synthetic files")
        ids.update(item["id"] for item in data.get("files", []))
        if not data.get("nextPageToken"):
            return ids
        params["pageToken"] = data["nextPageToken"]

def observe_file(token, label, folder_id, filename, file_id, download, payload):
    visible = file_id in list_file(token, folder_id, filename)
    status, content = request(download, token=token)
    matched = status == 200 and content == payload
    print(f"Client {label}: listed={visible}; download HTTP {status}; content matched={matched}.")
    return visible, status, matched

def drive_details(first, second, file_id, payload):
    encoded_id = quote(file_id, safe="")
    fresh = {"Cache-Control": "no-cache"}
    metadata_url = DRIVE + "/files/" + encoded_id + "?fields=sha256Checksum"
    status, body, original_headers = request_with_headers(metadata_url, token=first, extra_headers=fresh)
    checksum = require_json((status, body), "Read A5 checksum").get("sha256Checksum")
    print(f"A5 checksum: present={bool(checksum)}; matches={checksum == hashlib.sha256(payload).hexdigest()}.")

    download = DRIVE + "/files/" + encoded_id + "?alt=media"
    update = UPLOAD + "/files/" + encoded_id + "?uploadType=media"
    original_tag = original_headers.get("ETag")
    tag_url = metadata_url
    if not original_tag or original_tag.startswith("W/"):
        status, content, media_headers = request_with_headers(download, token=first, extra_headers=fresh)
        if status != 200 or content != payload:
            raise RuntimeError("A5 could not verify the original synthetic bytes.")
        original_tag = media_headers.get("ETag")
        tag_url = download
    if not original_tag or original_tag.startswith("W/"):
        print("A5 stale write: no strong ETag on metadata or media; conditional PATCH skipped.")
    else:
        fresh_bytes = b"PSC synthetic newer version"
        status, _ = request(update, token=second, body=fresh_bytes,
                            method="PATCH", content_type="text/plain")
        if status != 200:
            raise RuntimeError(f"Client B control write: HTTP {status}")
        status, new_bytes, _ = request_with_headers(download, token=first, extra_headers=fresh)
        tag_status, _, updated_headers = request_with_headers(tag_url, token=first, extra_headers=fresh)
        updated_tag = updated_headers.get("ETag")
        if status != 200 or new_bytes != fresh_bytes or tag_status != 200 or not updated_tag or updated_tag.startswith("W/") or updated_tag == original_tag:
            print("A5 stale write: changed bytes and a new strong ETag could not both be verified; conditional PATCH skipped.")
        else:
            for label, etag in (("current control", updated_tag), ("stale", original_tag)):
                candidate = f"PSC synthetic {label} write".encode()
                status, _ = request(update, token=first, body=candidate, method="PATCH",
                                    content_type="text/plain", extra_headers={"If-Match": etag})
                get_status, actual = request(download, token=first, extra_headers=fresh)
                if get_status != 200:
                    raise RuntimeError(f"Verify A5 {label} content: HTTP {get_status}")
                if label == "current control":
                    current_accepted = status == 200 and actual == candidate
                    print(f"A5 current If-Match control: HTTP {status}; bytes match={current_accepted}.")
                    if not current_accepted:
                        print("A5 stale write: current-tag control failed; stale PATCH skipped.")
                        break
                    fresh_bytes = candidate
                else:
                    print(f"A5 stale If-Match: HTTP {status}; newer bytes preserved={actual == fresh_bytes}; stale bytes present={actual == candidate}.")

def check_web_upload(first, second, folder_id, run_id):
    web_filename = f"psc-a5-web-{run_id}.txt"
    with tempfile.TemporaryDirectory(prefix="psc-a5-") as directory:
        fixture = Path(directory) / web_filename
        fixture.write_text("Synthetic PSC A5 web upload.\n", encoding="utf-8")
        print("A5 web test: Drive will open the synthetic test folder.")
        print(f"Upload this local file using Drive's New > File upload: {fixture}")
        webbrowser.open("https://drive.google.com/drive/folders/" + quote(folder_id, safe=""))
        print(f"Wait for {web_filename} to appear in the Drive folder. The existing probe-*.txt is the API-created control.")
        observed = input("Type the exact name of the new file shown in Drive, or type skip: ").strip()
        if observed != web_filename:
            print("A5 web test unverified: the exact browser upload was not confirmed.")
            return
        for attempt in range(3):
            first_count = len(list_file(first, folder_id, web_filename))
            second_count = len(list_file(second, folder_id, web_filename))
            print(f"A5 web upload: browser confirmed=True; attempt={attempt + 1}; client A matches={first_count}; client B matches={second_count}.")
            if first_count and second_count:
                break
            if attempt < 2:
                time.sleep(2)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client_a", type=Path)
    parser.add_argument("client_b", type=Path)
    parser.add_argument("--client-c", type=Path, help="Desktop app JSON from a different Cloud project")
    a5_mode = parser.add_mutually_exclusive_group()
    a5_mode.add_argument("--a5", action="store_true", help="Run all Drive details checks after the E1 control")
    a5_mode.add_argument("--a5-web-only", action="store_true", help="Run only the browser-upload check after the E1 control")
    args = parser.parse_args()
    paths = [args.client_a, args.client_b]
    if args.client_c:
        paths.append(args.client_c)
    clients = [credentials(path) for path in paths]
    if len({client["client_id"] for client in clients}) != len(clients):
        raise RuntimeError("Choose distinct Desktop app clients.")
    main_project = clients[0].get("project_id")
    if not main_project or clients[1].get("project_id") != main_project:
        raise RuntimeError("Clients A and B must come from the same PSC Test project.")
    if args.client_c:
        other_project = clients[2].get("project_id")
        if not other_project or other_project == main_project:
            raise RuntimeError("Client C must come from a separate Google Cloud test project.")
    tokens = [authorize(client, label) for client, label in zip(clients, "ABC")]
    accounts = [account(token) for token in tokens]
    if not accounts[0] or any(value != accounts[0] for value in accounts):
        raise RuntimeError("All clients must use the same dedicated test account. No files were created.")
    first, second = tokens[:2]

    run_id = secrets.token_hex(8)
    folder_name = f"PSC A1 test {run_id}"
    filename = f"probe-{run_id}.txt"
    payload = f"Synthetic PSC A1 test {run_id}\n".encode()
    folder = require_json(
        request(DRIVE + "/files?fields=id", token=first,
                body=json.dumps({"name": folder_name, "mimeType": FOLDER_TYPE}).encode(),
                content_type="application/json"),
        "Client A create synthetic folder",
    )
    folder_id = folder["id"]
    if not re.fullmatch(r"[A-Za-z0-9_-]+", folder_id):
        raise RuntimeError("Unexpected Drive file ID format.")
    print(f"Created test folder: {folder_name}", flush=True)
    boundary = "psc_a1_" + run_id
    metadata = json.dumps({"name": filename, "parents": [folder_id]}).encode()
    multipart = (
        f"--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n".encode()
        + metadata
        + f"\r\n--{boundary}\r\nContent-Type: text/plain\r\n\r\n".encode()
        + payload
        + f"\r\n--{boundary}--\r\n".encode()
    )
    file = require_json(
        request(UPLOAD + "/files?uploadType=multipart&fields=id", token=first,
                body=multipart, content_type=f"multipart/related; boundary={boundary}"),
        "Client A upload synthetic file",
    )
    file_id = file["id"]
    download = DRIVE + "/files/" + quote(file_id, safe="") + "?alt=media"

    listed = False
    for _ in range(5):
        if file_id in list_file(first, folder_id, filename):
            listed = True
            break
        time.sleep(2)
    status, content = request(download, token=first)
    if not listed or status != 200 or content != payload:
        raise RuntimeError("Client A control failed. The test is inconclusive.")
    print("Client A control: listed the synthetic file and read matching content.", flush=True)

    visible, status, matched = observe_file(second, "B", folder_id, filename, file_id, download, payload)
    same_project_passed = visible and matched
    if same_project_passed:
        print("A1 E1 desktop probe: PASS.")
    elif not visible and status in {403, 404}:
        print("A1 E1 desktop probe: client B could not see or read client A's file.")
    else:
        print("A1 E1 desktop probe: mixed or inconclusive result.")
    if args.a5 or args.a5_web_only:
        if not same_project_passed:
            raise RuntimeError("A5 needs the same-project read control to pass.")
        if args.a5:
            drive_details(first, second, file_id, payload)
        check_web_upload(first, second, folder_id, run_id)
    if args.client_c:
        visible, status, matched = observe_file(tokens[2], "C", folder_id, filename, file_id, download, payload)
        if visible and matched:
            print("A1 E3 desktop probe: cross-project client could list and read the file.")
        elif same_project_passed and not visible and status == 404:
            print("A1 E3 desktop probe: cross-project client could not see or read the file.")
        else:
            print("A1 E3 desktop probe: mixed or inconclusive result.")
    print("The synthetic folder remains in the test account for inspection.")

if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError, ValueError, KeyError) as error:
        if isinstance(error, RuntimeError):
            print(f"A1 stopped: {error}", file=sys.stderr)
        else:
            print(f"A1 stopped: {type(error).__name__}. Check the local credential files and connection.",
                  file=sys.stderr)
        sys.exit(1)
