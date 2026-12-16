"""Checks what scripts/audit_dependencies.py accepts and refuses."""
import datetime
import unittest

from audit_dependencies import problems

TODAY = datetime.date(2026, 11, 28)
FOUND = {
    "advisory": {"id": "RUSTSEC-2026-0001", "title": "A planted bug"},
    "package": {"name": "planted", "version": "1.0.0"},
    "versions": {"patched": [">=1.0.1"]},
}


def accepted(**changes):
    exception = {
        "id": "RUSTSEC-2026-0001",
        "package": "planted",
        "reason": "Not reached",
        "expires": TODAY + datetime.timedelta(days=30),
    }
    return {**exception, **changes}


class Problems(unittest.TestCase):
    def refused(self, why, found, *exceptions):
        lines = problems(found, exceptions, TODAY)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn(why, lines[0])

    def test_a_vulnerability_fails_and_an_exception_accepts_it(self):
        self.refused("planted 1.0.0", [FOUND])
        self.assertEqual(problems([FOUND], [accepted()], TODAY), [])

    def test_an_exception_holds_through_its_date_and_not_after(self):
        self.assertEqual(problems([FOUND], [accepted(expires=TODAY)], TODAY), [])
        yesterday = TODAY - datetime.timedelta(days=1)
        self.refused("expired", [FOUND], accepted(expires=yesterday))

    def test_an_exception_for_another_package_or_advisory_does_not_count(self):
        other = problems([FOUND], [accepted(package="other")], TODAY)
        self.assertEqual(len(other), 2, other)

    def test_an_exception_that_is_not_needed_fails(self):
        self.refused("no longer found", [], accepted())

    def test_an_exception_needs_a_reason_and_a_date_within_90_days(self):
        self.refused("reason", [], accepted(reason=" "))
        self.refused("date", [], accepted(expires="later"))
        far = TODAY + datetime.timedelta(days=91)
        self.refused("at most 90 days", [], accepted(expires=far))


if __name__ == "__main__":
    unittest.main()
