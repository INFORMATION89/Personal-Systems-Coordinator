#!/usr/bin/env python3
"""Keeps agents to the rules in AGENTS.md that they tend to skip. Claude Code and Codex run it by themselves.

1. Builds and tests get MINUTES per commit and BRANCH_MINUTES per branch, whichever session runs them.
   A message from the owner starts both again. A commit or a message from another session starts only the first.
2. Nothing takes over the owner's screen, mouse or phone until they say so.
3. One topic at a time: no question in the text plus a different one in the question box.
4. A force push goes to a pull request's own branch, never to main.
5. A merge asks the owner first, unless their last message said to ship or merge, or said yes to a question about it.
6. A branch on GitHub can be deleted without asking once its work is in main. .githooks/pre-push looks when it happens.
7. A quote added to docs/DECISIONS.md has to be in the owner's messages of the same session.

It saves no messages, only the minutes used and whether the owner said "use my screen" or "ship it".

If it can't read something it lets the command through, so it never blocks work by breaking.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.parse

MINUTES = 10
BRANCH_MINUTES = 30
BACKGROUND_MINUTES = 4  # a background run reports no length, so it counts as this

# Commands that only read or write text, so a build named inside them isn't one.
TEXT_ONLY = re.compile(r"\s*(git|gh|grep|rg|cat|echo|printf|sed|awk|head|tail|ls|find|diff|jq)\b")
HEAVY = re.compile(
    r"gradlew\b.*\b(test|assemble|build|lint|check|connected)|\bswift (build|test)\b|\bxcodebuild\b"
    r"|\bcargo (build|test|clippy|check|bench)\b|\b(npm|pnpm|yarn) (run )?(test|build|lint)\b|\bplaywright\b|\bpytest\b"
    r"|\b(build|test|measure|bench|check)[\w-]*\.(sh|ps1)\b"
)
SCREEN = re.compile(
    r"^\s*open\s+(?!-\w*g)(?=.*(\.app\b|-a\b|-b\b))|osascript.*\b(activate|keystroke|click)\b|\bscreencapture\b"
    r"|\bcliclick\b|xcodebuild.*UITests|gradlew.*connected\w*Test|\bemulator\b(?!.*-no-window).*-avd|\badb shell (input|am start)"
)
SCREEN_OK = re.compile(r"\b(use|take|with|on) my (screen|phone)\b|\b(usa|en) mi (pantalla|tel[eé]fono|celular)\b", re.I)
COMMIT = re.compile(r"(^|[;&|\n]\s*)git\s+(-\S+\s+\S+\s+)*commit\b")
MERGE = re.compile(r"(^|[;&|\n]\s*)((then|do|else)\s+)?gh pr merge\b")
SHIP = re.compile(r"\b(ship|merge) (it|this|that|them|these|those|both|all|everything|(the )?(pr|pull request)s?)\b|\bmerge #?\d+\b(?!\.\d)|\bfull send\b"
                  r"|\b(s[uú]belo|haz(le)? merge|m[eé]rgealo)\b", re.I)
SEVERAL = re.compile(r"\b(them|these|those|both|all|everything|prs|pull requests|todo?s)\b|\d+\D+\d", re.I)
YES = re.compile(r"\s*(yes|yep|yeah|sure|ok|okay|go ahead|do it|please do|s[ií](?=\s*([,.!]|$))|claro|dale|hazlo)(?!\w)(?!.*\b(no|not|don'?t|but|wait|except|pero|espera)\b)[^?\n]{0,40}$", re.I)
PUSH = r"\s*((if|then|do|else|!)\s+|[({]\s*|\w+=\S*\s+)*git\s+(-\S+\s+\S+\s+)*push\b"
DELETE = re.compile(PUSH + r".*\s(--delete|-d|--prune|--mirror|[\"']?:\S)")
DELETE_ANYWAY = re.compile(r"(^|[;&|\n(]\s*|\s)DELETE_UNMERGED=")
# Reading, and updating the local copy. None of these can lose work.
ROUTINE = re.compile(r"\s*(cd \S+|git ((fetch|status|log|diff)( .*)?|switch (-q )?(main|-c \S+)|switch -qc \S+|merge (-q )?--ff-only( -q)?( origin/main)?)"
                     r"|gh (pr (view|checks|list|diff)|run (list|view))\b(?!.*(\s-w\b|--web)).*|(cut|head|tail|echo)\b.*)?\s*$")
DELETE_BY_API = re.compile(r"\bgh api\b(?=.*\bDELETE\b).*\bgit/refs/heads/")
SCREEN_NO = re.compile(r"\b(don'?t|do not|never|stop|without|no|not|nothing|before|sin|antes)\b[^.!?\n]{0,25}$", re.I)
QUOTE = re.compile(r'^\+\W*Owner\W*[\u201c"](.{2,})[\u201d"]', re.M)  # with a place and date in brackets it isn't checked
NOT_OWNER = re.compile(r"^\s*(<|Another (Claude )?session sent|A message from )", re.I)


def path_for(session):
    return os.path.join(tempfile.gettempdir(), "guard-" + re.sub(r"\W", "", session or "none") + ".json")


def load(path, empty):
    try:
        with open(path, encoding="utf-8") as f:
            return {**empty, **json.load(f)}
    except (OSError, ValueError):
        return empty


def save(path, state):
    with open(path, "w", encoding="utf-8") as f:
        json.dump(state, f)


def git(folder, *args):
    run = subprocess.run(["git", *args], cwd=folder or None, capture_output=True, text=True, encoding="utf-8", errors="replace")
    return run.stdout.strip() if run.returncode == 0 else ""


def shared_folder(folder):
    """A folder inside .git that every session and worktree of this repo sees, or None outside a repo."""
    common = git(folder, "rev-parse", "--path-format=absolute", "--git-common-dir")
    if not common:
        return None
    path = os.path.join(common, "agent-guard")
    os.makedirs(path, exist_ok=True)
    if os.path.exists(os.path.join(path, "owner.txt")):  # an earlier version saved the owner's messages here
        os.remove(os.path.join(path, "owner.txt"))
    return path


def words(text):
    return " ".join(re.findall(r"\w+", text.lower()))


def texts(content):
    blocks = [{"type": "text", "text": content}] if isinstance(content, str) else content or []
    return [str(b.get("text", "")) for b in blocks if isinstance(b, dict) and b.get("type") == "text"]


def owner_messages(transcript):
    """What the owner typed or picked in this session, read from the record Claude Code and Codex keep themselves."""
    found, boxes = [], set()
    try:
        with open(transcript, encoding="utf-8") as f:
            lines = f.readlines()
    except (OSError, TypeError):
        return []
    for line in lines:
        try:
            entry = json.loads(line)
        except ValueError:
            continue
        if entry.get("isMeta") or entry.get("isCompactSummary") or entry.get("isSidechain"):
            continue
        typed = (entry.get("payload") or {}).get("item") or {}  # Codex
        if typed.get("type") == "UserMessage":
            found += [t for t in texts(typed.get("content")) if not NOT_OWNER.match(t)]
            continue
        content, waiting = (entry.get("message") or {}).get("content"), entry.get("attachment") or {}
        blocks = [b for b in content if isinstance(b, dict)] if isinstance(content, list) else []
        if entry.get("type") == "assistant":
            boxes |= {b.get("id") for b in blocks if b.get("name") == "AskUserQuestion"}
        elif entry.get("type") == "user":
            found += [t for t in texts(content) if not NOT_OWNER.match(t)]
            if any(b.get("tool_use_id") in boxes for b in blocks):
                result = entry.get("toolUseResult")
                found += (map(str, (result.get("answers") or {}).values()) if isinstance(result, dict)
                          else re.findall(r'="([^"]*)"', str(result)))
        elif waiting.get("type") == "queued_command":  # typed while the agent was working
            found += [t for t in texts(waiting.get("prompt")) if not NOT_OWNER.match(t)]
    return [words(t) for t in found]


def invented_quote(folder, transcript):
    """A quote this commit adds to the decisions that the owner didn't write in this session, or None."""
    quotes = QUOTE.findall(git(folder, "diff", "HEAD", "--unified=0", "--no-color", "--no-ext-diff", "--", ":/docs/DECISIONS.md"))
    messages = owner_messages(transcript) if quotes else []
    return next((q for q in quotes if messages and not any(words(q) in m for m in messages)), None)


def parts(command):
    """The commands joined in one, without the text a here-document writes."""
    command = re.sub(r"<<-?\s*['\"]?(\w+)['\"]?.*?\n\s*\1\b", "", command, flags=re.S)
    return re.split(r"[;&|\n]+", command)


def runs(pattern, command):
    """True when a part of the command starts what the pattern looks for, not when it only mentions it."""
    return any(pattern.search(part) for part in parts(command) if not TEXT_ONLY.match(part))


def delete_is_checked(folder):
    """True when git runs .githooks/pre-push here, which looks at each branch right when it's deleted."""
    hooks = os.path.join(git(folder, "rev-parse", "--show-toplevel"), git(folder, "rev-parse", "--git-path", "hooks"), "pre-push")
    try:
        with open(hooks, encoding="utf-8") as f:
            return "guard.py pre-push" in f.read()
    except OSError:
        return False


def in_main(sha, branch, main):
    """True when a branch's work is in main. After a squash merge only the pull request shows it."""
    if subprocess.run(["git", "merge-base", "--is-ancestor", sha, f"origin/{main}"], capture_output=True).returncode == 0:
        return True
    if git(None, "merge-tree", "--write-tree", f"origin/{main}", sha) == git(None, "rev-parse", f"origin/{main}^{{tree}}"):
        return True  # merging it would change nothing
    found = subprocess.run(
        ["gh", "api", "repos/{owner}/{repo}/pulls?state=closed&head={owner}:" + urllib.parse.quote(branch, safe=""),
         "--jq", ".[] | select(.merged_at and .base.ref == .base.repo.default_branch) | .head.sha"], capture_output=True, text=True)
    return sha in found.stdout.split()


def own_push(part, branch):
    """True for a normal push of the branch this session is on, which isn't main."""
    words = part.split("push", 1)[1].split()
    flags = [w for w in words if w.startswith("-") and not w.startswith("--force-with-lease")]
    return branch not in ("", "main", "master") and set(flags) <= {"-u", "-q", "-qu", "-uq", "--quiet", "--set-upstream"} \
        and {w for w in words if not w.startswith("-")} <= {"origin", "HEAD", branch}


def may_run(command, folder, ship):
    """True when Codex can skip its question: only steps the rules in AGENTS.md already let it take by itself."""
    command = re.sub(r"2>(&1|/dev/null)", "", command)
    if re.search(r"[$`<>(){}]|hooksPath|--no-verify|--output|--admin", command):
        return False
    new = re.search(r"\bgit switch -q?c (\S+)", command)
    branch = new.group(1) if new else git(folder, "branch", "--show-current")
    for part in parts(command):
        if MERGE.match(part.strip()):
            fine = ship
        elif DELETE.match(part):
            fine = not re.search(r"[\s:/](main|master)[\"']?(\s|$)|DELETE_UNMERGED|--mirror|--prune|--force(?!-with-lease)|\s-f\b", part) and delete_is_checked(folder)
        elif re.match(PUSH, part):
            fine = own_push(part, branch)
        else:
            fine = ROUTINE.match(part)
        if not fine:
            return False
    return True


def check_deletes():
    """Run by .githooks/pre-push with git's list of branches to delete. Prints "checked" when all of them may go."""
    main_branch = git(None, "rev-parse", "--abbrev-ref", "origin/HEAD").replace("origin/", "", 1) or "main"
    agreed = re.split(r"[\s,]+", os.environ.get("DELETE_UNMERGED", ""))
    wanted = [(ref[11:], sha) for _, _, ref, sha in map(str.split, sys.stdin) if ref.startswith("refs/heads/") and sha.strip("0")]
    git(None, "fetch", "-q", "origin", main_branch, *(branch for branch, _ in wanted))
    for branch, sha in wanted:
        if branch in (main_branch, "main", "master"):
            return f"Nothing was deleted. {branch} is never deleted."
        if branch not in agreed and not in_main(sha, branch, main_branch):
            return (f"Nothing was deleted. {branch} has work that isn't in {main_branch}. Tell the owner in plain words what it holds and "
                    f"ask if it can go. After their yes: DELETE_UNMERGED={branch} git push origin --delete {branch}")
    return "checked"


def force_push_to_main(command, folder):
    for part in re.split(r"[;&|\n]+", command):
        if not re.match(r"\s*git\s+(-C\s+\S+\s+)?push\b.*(--force|\s-f\b|\s\+\S)", part):
            continue
        targets = [w for w in part.split("push", 1)[1].split() if not w.startswith("-")][1:]
        if targets and "HEAD" not in targets:
            return any(re.search(r"(^|[:/+])(main|master)$", t.strip("\"'")) for t in targets)
        return git(folder, "branch", "--show-current") in ("main", "master")
    return False


def ship_word(prompt, question=""):
    """"one" or "several" when the owner says to merge, or says a plain yes to "Should I merge it?". Otherwise ""."""
    if not said(SHIP, prompt):
        if not (YES.match(prompt) and re.search(r"\b(merge|ship)\b", question, re.I)) or re.search(r"\bor\b", question):
            return ""
        prompt = question
    asked = re.search(r"\b(ship|merge)\b[^.!?\n]*", prompt, re.I)
    return "several" if asked and SEVERAL.search(asked.group()) and not re.match(r"\w+ (it|this|that)\b", asked.group()) else "one"


def picked(transcript):
    """The question and answer the owner last picked in a box, with its id, if they wrote nothing since."""
    try:
        with open(transcript, encoding="utf-8") as f:
            lines = f.readlines()[-200:]
    except (OSError, TypeError):
        return None
    for line in reversed(lines):
        try:
            entry = json.loads(line)
        except ValueError:
            continue
        result = entry.get("toolUseResult")
        if entry.get("type") == "user" and isinstance(result, dict) and isinstance(result.get("answers"), dict):
            return entry.get("uuid"), " ".join(result["answers"]), " ".join(map(str, result["answers"].values()))
        if entry.get("type") == "user" and any(not NOT_OWNER.match(t) for t in texts((entry.get("message") or {}).get("content"))):
            return None
    return None


def said(pattern, prompt):
    """True when the owner tells the agent to do it. "Don't merge it" and "should we merge it?" don't count."""
    prompt = prompt.replace("\u2019", "'")
    return any(not SCREEN_NO.search(prompt[:m.start()]) and not re.match(r"[^.!?\n]*\?", prompt[m.end():])
               for m in pattern.finditer(prompt))


def deny(reason, decision="deny"):
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse", "permissionDecision": decision, "permissionDecisionReason": reason}}))


def question_in_text(transcript):
    """The question that ends a line of the agent's own text since the last message to it, or "" without one."""
    try:
        with open(transcript, encoding="utf-8") as f:
            lines = f.readlines()[-200:]
    except (OSError, TypeError):
        return ""
    for line in reversed(lines):
        try:
            entry = json.loads(line)
        except ValueError:
            continue
        content, codex = (entry.get("message") or {}).get("content"), (entry.get("payload") or {}).get("item") or {}
        if codex.get("type") == "UserMessage":
            return ""
        if codex.get("type") == "AgentMessage":
            entry, content = {"type": "assistant"}, [{"type": "text", "text": str(b.get("text", ""))} for b in codex.get("content") or []]
        if entry.get("type") == "user" and (isinstance(content, str) or any(
                b.get("type") == "text" for b in content or [] if isinstance(b, dict))):
            return ""
        if entry.get("type") == "assistant" and isinstance(content, list):
            for block in content:
                asked = re.findall(r"[^.!?\n]*\?(?=[*_)\"']*\s*$)", block["text"], re.M) if block.get("type") == "text" else []
                if asked:
                    return asked[-1]
    return ""


def main():
    data = json.loads(sys.stdin.buffer.read())
    event, tool, cwd = data.get("hook_event_name"), data.get("tool_name", ""), data.get("cwd")
    command = str((data.get("tool_input") or {}).get("command", ""))
    if event == "UserPromptSubmit" and re.match(r"\s*<(task-notification|system-reminder)", str(data.get("prompt", ""))):
        return
    shared = shared_folder(cwd)
    branch = re.sub(r"\W", "-", git(cwd, "branch", "--show-current") or "none")
    path = path_for(data.get("session_id"))
    time_path = os.path.join(shared, f"time-{branch}.json") if shared else path + ".time"
    state = load(path, {"running": {}, "screen": False, "asked": False, "ship": "", "picked": ""})
    spent = load(time_path, {"piece": 0, "branch": 0})
    now, call, codex = time.time(), data.get("tool_use_id", ""), sys.argv[1:] == ["codex"]

    if event == "UserPromptSubmit":
        prompt = str(data.get("prompt", ""))
        owner = not NOT_OWNER.match(prompt)
        ship = ship_word(prompt, question_in_text(data.get("transcript_path"))) if owner else ""
        state = {**state, "running": {}, "screen": owner and said(SCREEN_OK, prompt), "asked": False, "ship": ship}
        spent = {"piece": 0, "branch": 0 if owner else spent["branch"]}

    elif event == "PreToolUse":
        quote = invented_quote(cwd, data.get("transcript_path")) if COMMIT.search(command) else None
        if quote:
            deny(f'docs/DECISIONS.md quotes the owner as "{quote}", but they didn\'t write that in this session. Copy their exact '
                 'words, or ask them. If they said it somewhere else, say where:  Owner (chat, 2027-01-10): "..."')
            return
        if tool == "AskUserQuestion":
            if state["asked"] or not question_in_text(data.get("transcript_path")):
                return
            state["asked"] = True
            deny("Your text already asks the owner something. Ask one topic at a time: put that question in the box, "
                 "or drop it, and keep the other one in docs/STATUS.md under Waiting for the owner.")
        elif tool.startswith("mcp__computer-use") or runs(SCREEN, command):
            if not state["screen"]:
                deny("This takes over the owner's screen or phone while they work. Build in the background instead "
                     "(on a Mac, open -g), and tell them up to three things to try. It's fine once they say \"use my screen\".")
            return
        elif force_push_to_main(command, cwd):
            deny("This force pushes main. Only a pull request's own branch can be force pushed.")
            return
        elif DELETE_ANYWAY.search(command):
            if not codex:  # Codex asks by itself, because its rules don't allow this one
                deny("Deletes a branch on GitHub with work that isn't in main. That work would be gone.", "ask")
            return
        elif DELETE_BY_API.search(command):
            deny("Use git push origin --delete, which first checks that the branch's work is in main.")
            return
        elif any(DELETE.match(part) for part in parts(command)) and ("hooksPath" in command or not delete_is_checked(cwd)):
            deny("The check for deleting branches is off in this copy. If .githooks/pre-push is here, run "
                 "git config core.hooksPath .githooks and try again. If not, switch to an up to date main first.")
            return
        elif MERGE.search(command):
            box = None if state["ship"] else picked(data.get("transcript_path"))
            if box and box[0] != state["picked"]:
                state["ship"], state["picked"] = ship_word(box[2], box[1]), box[0]
                save(path, state)
            if not state["ship"]:
                deny("Merges to main. The owner hasn't said to ship or merge in their last message. Ask them first.",
                     "deny" if codex else "ask")  # Codex can only be told no
            elif not codex:
                deny("The owner said to ship it.", "allow")
            return
        elif runs(HEAVY, command):
            if spent["piece"] >= MINUTES * 60 or spent["branch"] >= BRANCH_MINUTES * 60:
                deny(f"Builds and tests have used {round(spent['piece'] / 60)} minutes since the last commit and "
                     f"{round(spent['branch'] / 60)} on this branch. The limits are {MINUTES} and {BRANCH_MINUTES}. "
                     "Stop testing. Commit and push what works, and say in one line what isn't checked. "
                     "Only the owner can give more.")
                return
            if (data.get("tool_input") or {}).get("run_in_background"):
                spent = {k: v + BACKGROUND_MINUTES * 60 for k, v in spent.items()}
            else:
                state["running"][call] = now
        else:
            return

    elif event == "PermissionRequest":  # Codex only: it's about to ask the owner
        if may_run(command, cwd, state["ship"]):
            print(json.dumps({"hookSpecificOutput": {"hookEventName": event, "decision": {"behavior": "allow"}}}))
        return

    elif event in ("PostToolUse", "PostToolUseFailure"):
        started = state["running"].pop(call, None)
        if started:
            spent = {k: v + now - started for k, v in spent.items()}
        if event == "PostToolUse" and re.search(r"\bgit commit\b", command):
            spent["piece"] = 0
        elif event == "PostToolUse" and MERGE.search(command):
            state["ship"] = "several" if state["ship"] == "several" else ""
        elif not started:
            return
    else:
        return

    save(path, state)
    save(time_path, spent)


if __name__ == "__main__":
    if sys.argv[1:] == ["pre-push"]:
        print(check_deletes())
        sys.exit()
    try:
        main()
    except Exception as error:  # never block work because the guard itself broke
        print(f"guard.py: {error}", file=sys.stderr)
