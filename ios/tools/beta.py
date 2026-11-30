#!/usr/bin/env python3
"""Hand an uploaded build to the public TestFlight group and submit it to Beta App Review.

  ios/tools/beta.py <build number> [--wait <minutes>]

Waits until App Store Connect has processed the build, writes What to Test from the newest
iOS items in site/changelog.json, adds the build to the group named Public (the one with the
public link) and submits it for review unless it is already submitted or approved.
Needs a key with the App Manager role (ASC_KEY_ID, ASC_ISSUER_ID, ASC_KEY_PATH, as asc.py).
"""
import json, os, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from asc import call

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
BUNDLE = "com.rrimoe.katydid.ios"
GROUP = "Public"


def ok(status, reply, what):
    if status >= 400:
        sys.exit(f"beta.py: {what}: {status} {json.dumps(reply.get('errors'), ensure_ascii=False)[:600]}")
    return reply


def what_to_test():
    log = json.load(open(os.path.join(ROOT, "site", "changelog.json"), encoding="utf-8"))
    for release in log:
        items = [i["title"] for i in release["items"] if "ios" in i["platforms"]]
        if items:
            return "\n".join(f"• {t}" for t in items)[:3900]
    return ""


def main():
    if len(sys.argv) < 2 or not sys.argv[1].isdigit():
        sys.exit(__doc__)
    number = sys.argv[1]
    wait = float(sys.argv[sys.argv.index("--wait") + 1]) if "--wait" in sys.argv else 30
    app = ok(*call("GET", f"/v1/apps?filter[bundleId]={BUNDLE}"), "app")["data"][0]["id"]

    deadline = time.time() + wait * 60
    while True:
        found = ok(*call("GET", f"/v1/builds?filter[app]={app}&filter[version]={number}&include=buildBetaDetail"), "build")
        state = found["data"][0]["attributes"]["processingState"] if found["data"] else "NOT_UPLOADED"
        if state == "VALID":
            build = found["data"][0]["id"]
            break
        if state in ("FAILED", "INVALID") or time.time() > deadline:
            sys.exit(f"beta.py: build {number} is {state}")
        print(f"build {number}: {state}, waiting")
        time.sleep(60)

    notes = what_to_test()
    have = ok(*call("GET", f"/v1/builds/{build}/betaBuildLocalizations"), "notes")["data"]
    for loc in ("zh-Hans", "en-US"):
        mine = [x for x in have if x["attributes"]["locale"] == loc]
        if mine:
            ok(*call("PATCH", f"/v1/betaBuildLocalizations/{mine[0]['id']}", {"data": {
                "type": "betaBuildLocalizations", "id": mine[0]["id"], "attributes": {"whatsNew": notes}}}), "notes")
        else:
            ok(*call("POST", "/v1/betaBuildLocalizations", {"data": {
                "type": "betaBuildLocalizations", "attributes": {"locale": loc, "whatsNew": notes},
                "relationships": {"build": {"data": {"type": "builds", "id": build}}}}}), "notes")

    groups = ok(*call("GET", f"/v1/apps/{app}/betaGroups"), "groups")["data"]
    group = next((g for g in groups if g["attributes"]["name"] == GROUP), None)
    if not group:
        sys.exit(f"beta.py: no TestFlight group named {GROUP}")
    ok(*call("POST", f"/v1/betaGroups/{group['id']}/relationships/builds",
             {"data": [{"type": "builds", "id": build}]}), "group")

    detail = ok(*call("GET", f"/v1/builds/{build}/buildBetaDetail"), "detail")["data"]["attributes"]
    if detail["externalBuildState"] == "READY_FOR_BETA_SUBMISSION":
        sub = ok(*call("POST", "/v1/betaAppReviewSubmissions", {"data": {
            "type": "betaAppReviewSubmissions",
            "relationships": {"build": {"data": {"type": "builds", "id": build}}}}}), "submit")
        print(f"build {number}: submitted, {sub['data']['attributes']['betaReviewState']}")
    else:
        print(f"build {number}: {detail['externalBuildState']}")
    print(f"public link: {group['attributes'].get('publicLink')}")


if __name__ == "__main__":
    main()
