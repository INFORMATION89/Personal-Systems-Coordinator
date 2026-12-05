import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from android_notices import android_notice_diff  # noqa: E402


def component(group, name, version, licenses=True):
    entry = {"group": group, "name": name, "version": version}
    if licenses:
        entry["licenses"] = [{"license": {"id": "Apache-2.0"}}]
    return entry


class AndroidNoticeDiff(unittest.TestCase):
    def test_reports_each_kind_of_difference(self):
        report = android_notice_diff(
            [
                {
                    "components": [
                        component("net.java.dev.jna", "jna", "5.18.1"),
                        component("androidx.core", "core", "1.13.0"),
                        component("com.example", "new", "1", licenses=False),
                        component("psc.android", "own", "1"),
                    ]
                }
            ]
        )
        self.assertEqual(report["not_in_inventory"], ["com.example:new:1"])
        self.assertEqual(report["no_declared_license"], ["com.example:new:1"])
        self.assertEqual(
            report["version_changed"],
            [{"component": "androidx.core:core", "recorded": "1.10.0", "resolved": "1.13.0"}],
        )
        self.assertIn("androidx.lifecycle:lifecycle-common", report["not_resolved"])


if __name__ == "__main__":
    unittest.main()
