import io
import json
import os
import sys
import unittest
from unittest import mock

import garmin_steps as g


class T(unittest.TestCase):
    def test_summarize(self):
        self.assertEqual(g.summarize({"totalSteps": 8214, "dailyStepGoal": 10000}), {"steps": 8214, "goal": 10000})
        self.assertEqual(g.summarize({"totalSteps": None, "dailyStepGoal": 10000}), {"steps": 0, "goal": 10000})
        self.assertIsNone(g.summarize({}))
        self.assertIsNone(g.summarize({"totalSteps": 5}))

    def test_bool_and_negative_rejected(self):
        self.assertIsNone(g.summarize({"totalSteps": True, "dailyStepGoal": 10000}))
        self.assertIsNone(g.summarize({"totalSteps": -5, "dailyStepGoal": 10000}))

    def test_tokenstore_default(self):
        with mock.patch.dict(os.environ, {}, clear=True), mock.patch.dict(os.environ, {"HOME": "/h"}):
            self.assertEqual(g.tokenstore(), "/h/.local/state/obsctl/garmin")

    def test_tokenstore_env(self):
        with mock.patch.dict(os.environ, {"GARMINTOKENS": "/x"}):
            self.assertEqual(g.tokenstore(), "/x")

    def test_fetch_not_logged_in_exit_2(self):
        with mock.patch.dict(os.environ, {"GARMINTOKENS": "/nonexistent/obsctl-garmin"}):
            self.assertEqual(g.main(["garmin-steps"]), 2)

    def run_fetch(self, env, summary, acts):
        client = mock.Mock()
        client.get_user_summary.return_value = summary
        client.get_activities_by_date.return_value = acts
        module = mock.Mock(Garmin=mock.Mock(return_value=client))
        env = dict(env, GARMINTOKENS="/")
        out = io.StringIO()
        with mock.patch.dict(os.environ, env), mock.patch.dict(sys.modules, {"garminconnect": module}), mock.patch("sys.stdout", out):
            self.assertEqual(g.main(["garmin-steps"]), 0)
        return json.loads(out.getvalue())

    def test_goal_override(self):
        self.assertEqual(g.goal_override({"OBSCTL_STEP_GOAL": "10000"}), 10000)
        self.assertIsNone(g.goal_override({}))
        out = self.run_fetch({"OBSCTL_STEP_GOAL": "10000"}, {"totalSteps": 5, "dailyStepGoal": 7000}, [])
        self.assertEqual(out["goal"], 10000)

    def test_goal_override_bad(self):
        for bad in ("abc", "0"):
            self.assertIsNone(g.goal_override({"OBSCTL_STEP_GOAL": bad}))
            out = self.run_fetch({"OBSCTL_STEP_GOAL": bad}, {"totalSteps": 5, "dailyStepGoal": 7000}, [])
            self.assertEqual(out["goal"], 7000)

    def test_example(self):
        raw = [{"activityName": "Harnett County Running", "activityType": {"typeKey": "running"}, "startTimeLocal": "2026-11-30 05:35:57", "duration": 742.25, "distance": 1620.81}]
        self.assertEqual(g.activities(raw), [{"kind": "running", "secs": 742, "meters": 1621}])
        self.assertEqual(g.activities([]), [])

    def test_name_never_output(self):
        raw = [{"activityName": "Harnett County Running", "activityType": {"typeKey": "running"}, "startTimeLocal": "2026-11-30 05:35:57", "duration": 7.0, "distance": 1.0}]
        self.assertNotIn("Harnett", json.dumps(g.activities(raw)))
        out = self.run_fetch({}, {"totalSteps": 5, "dailyStepGoal": 7000}, raw)
        self.assertNotIn("Harnett", json.dumps(out))

    def test_kind_sanitized(self):
        raw = [{"activityType": {"typeKey": "Run<script>"}, "startTimeLocal": "2026-11-30 05:35:57", "duration": 7.0, "distance": 1.0}]
        self.assertEqual(g.activities(raw)[0]["kind"], "other")

    def test_null_distance(self):
        raw = [{"activityType": {"typeKey": "yoga"}, "startTimeLocal": "2026-11-30 05:35:57", "duration": 60.0, "distance": None}]
        self.assertEqual(g.activities(raw), [{"kind": "yoga", "secs": 60, "meters": 0}])

    def test_order_and_cap(self):
        raw = [{"activityType": {"typeKey": "running"}, "startTimeLocal": f"2026-11-30 0{h}:00:00", "duration": float(h), "distance": 1.0} for h in (3, 6, 1, 5)]
        self.assertEqual([a["secs"] for a in g.activities(raw)], [6, 5, 3])

    def test_bad_entries_skipped(self):
        ok = {"activityType": {"typeKey": "running"}, "startTimeLocal": "2026-11-30 05:00:00", "duration": 5.0, "distance": 1.0}
        raw = ["x", None, {"startTimeLocal": "2026-11-30 06:00:00"}, dict(ok, duration=-1.0), ok]
        self.assertEqual(g.activities(raw), [{"kind": "running", "secs": 5, "meters": 1}])


if __name__ == "__main__":
    unittest.main()
