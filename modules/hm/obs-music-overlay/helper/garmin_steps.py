"""Print today's Garmin step count as one JSON line, or log in interactively."""
import getpass
import json
import os
import re
import sys
from datetime import date


def tokenstore():
    env = os.environ.get("GARMINTOKENS")
    if env:
        return env
    return os.path.expanduser("~/.local/state/obsctl/garmin")


def _is_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


def summarize(summary):
    steps = summary.get("totalSteps")
    goal = summary.get("dailyStepGoal")
    if steps is None:
        steps = 0
    if not _is_int(steps) or steps < 0:
        return None
    if not _is_int(goal) or goal <= 0:
        return None
    return {"steps": steps, "goal": goal}


def goal_override(env):
    raw = env.get("OBSCTL_STEP_GOAL")
    if raw is None:
        return None
    try:
        goal = int(raw.strip())
    except ValueError:
        return None
    return goal if goal > 0 else None


KIND_RE = re.compile(r"[a-z_]{1,32}")


def activities(raw):
    """Up to three newest activities; activityName is never read."""
    found = []
    if not isinstance(raw, list):
        return []
    for item in raw:
        if not isinstance(item, dict):
            continue
        duration = item.get("duration")
        distance = item.get("distance")
        start = item.get("startTimeLocal")
        if distance is None:
            distance = 0
        numbers = (duration, distance)
        if any(isinstance(n, bool) or not isinstance(n, (int, float)) for n in numbers):
            continue
        if duration < 0 or distance < 0 or not isinstance(start, str):
            continue
        kind_info = item.get("activityType")
        kind = kind_info.get("typeKey") if isinstance(kind_info, dict) else None
        if not isinstance(kind, str) or not KIND_RE.fullmatch(kind):
            kind = "other"
        found.append((start, {"kind": kind, "secs": round(duration), "meters": round(distance)}))
    found.sort(key=lambda pair: pair[0], reverse=True)
    return [entry for _, entry in found[:3]]


def login(path):
    from garminconnect import Garmin

    email = input("Garmin email: ")
    password = getpass.getpass("Garmin password: ")
    os.makedirs(path, mode=0o700, exist_ok=True)
    Garmin(email, password, prompt_mfa=lambda: input("MFA code: ")).login(path)
    print("logged in")
    return 0


def fetch(path):
    if not os.path.isdir(path):
        print("not logged in; run: garmin-steps login", file=sys.stderr)
        return 2
    try:
        from garminconnect import Garmin

        client = Garmin()
        client.login(path)
        today = date.today().isoformat()
        result = summarize(client.get_user_summary(today))
        if result is not None:
            goal = goal_override(os.environ)
            if goal is not None:
                result["goal"] = goal
            try:
                result["activities"] = activities(client.get_activities_by_date(today, today))
            except Exception:
                result["activities"] = []
    except Exception as e:
        print(type(e).__name__, file=sys.stderr)
        return 1
    if result is None:
        print("unusable summary", file=sys.stderr)
        return 1
    print(json.dumps(result))
    return 0


def main(argv):
    path = tokenstore()
    if len(argv) > 1 and argv[1] == "login":
        return login(path)
    return fetch(path)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
