# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for check.py: python3 -m unittest test_check (in this folder)."""

import copy
import unittest

import check


def line(text, key, kind, **v):
    return {"line": text, "key": key, "verdict": dict(kind=kind, **v)}


DOCKER_RUN = {
    "id": "docker",
    "result": {
        "ending": "finished", "code": 0, "knownAs": None, "recipeFor": "docker",
        "commands": [], "installed": None,
        "lines": [
            line("sudo -E sh -c 'apt-get -qq update'", "apt-get -qq update", "not-needed"),
            line("sudo -E sh -c 'apt-get install -y docker-ce'", "install docker-ce", "recipe",
                 recipes=["docker"]),
        ],
    },
    "versions": [],
}
UV_RUN = {
    "id": "uv",
    "result": {
        "ending": "finished", "code": 0, "knownAs": "astral.sh/uv", "recipeFor": None,
        "commands": [{"name": "uv", "path": ".local/bin/uv"}], "installed": {"id": "uv", "files": 2},
        "lines": [],
    },
    "versions": [{"name": "uv", "exit": 0, "first": "uv 0.13.12"}],
}


def script(record, **extra):
    return dict(id=record["id"], expect=check.proposal(record), **extra)


class Compare(unittest.TestCase):
    def test_the_same_run_passes(self):
        for run in (DOCKER_RUN, UV_RUN):
            self.assertEqual(check.compare(script(run), run), ("pass", []))

    def test_a_recipe_line_left_uncovered_fails(self):
        run = copy.deepcopy(DOCKER_RUN)
        run["result"]["lines"].append(
            line("sudo systemctl enable containerd", "systemctl enable containerd", "unknown"))
        result, msgs = check.compare(script(DOCKER_RUN), run)
        self.assertEqual(result, "fail")
        self.assertIn("doesn't cover", msgs[0])

    def test_a_translated_line_gone_unknown_fails(self):
        run = copy.deepcopy(DOCKER_RUN)
        run["result"]["lines"][1]["verdict"] = {"kind": "unknown"}
        self.assertEqual(check.compare(script(DOCKER_RUN), run)[0], "fail")

    def test_a_new_not_needed_line_is_changed(self):
        run = copy.deepcopy(DOCKER_RUN)
        run["result"]["lines"].append(line("sudo apt-key add -", "apt-key add -", "not-needed"))
        self.assertEqual(check.compare(script(DOCKER_RUN), run)[0], "changed")

    def test_a_new_unknown_line_outside_a_recipe_is_changed(self):
        run = copy.deepcopy(UV_RUN)
        run["result"]["lines"].append(line("sudo mv x /usr/bin/x", "mv x /usr/bin/x", "unknown"))
        self.assertEqual(check.compare(script(UV_RUN), run)[0], "changed")

    def test_what_it_looked_for_and_printed_is_checked_when_expected(self):
        run = copy.deepcopy(UV_RUN)
        run["result"].update(ending="failed", notFound=["glslangValidator"],
                             askedLines=["apt-get install glslang-tools"])
        expect = dict(check.proposal(run), notFound=["glslangValidator"],
                      askedLines=["apt-get install glslang-tools"])
        self.assertEqual(check.compare(dict(id="uv", expect=expect), run), ("pass", []))
        run["result"]["notFound"] = []
        result, msgs = check.compare(dict(id="uv", expect=expect), run)
        self.assertEqual(result, "fail")
        self.assertIn("tools it looked for", msgs[0])
        # Older expectations without the fields still pass.
        self.assertEqual(check.compare(script(UV_RUN), UV_RUN), ("pass", []))

    def test_a_line_wrapped_differently_passes(self):
        # The key is the same, so `sudo -E sh -c` vs `sudo` doesn't matter.
        run = copy.deepcopy(DOCKER_RUN)
        run["result"]["lines"][1]["line"] = "sudo apt-get install docker-ce"
        self.assertEqual(check.compare(script(DOCKER_RUN), run)[0], "pass")

    def test_a_download_failure_fails(self):
        run = copy.deepcopy(UV_RUN)
        run["result"].update(ending="failed", code=22, commands=[], installed={"error": "nothing"})
        run["versions"] = []
        result, msgs = check.compare(script(UV_RUN), run)
        self.assertEqual(result, "fail")
        self.assertTrue(any("ended failed" in m for m in msgs))
        self.assertTrue(any("no longer installs the command uv" in m for m in msgs))

    def test_a_command_that_no_longer_starts_fails(self):
        run = copy.deepcopy(UV_RUN)
        run["versions"][0].update(exit=127, first="not found")
        self.assertEqual(check.compare(script(UV_RUN), run)[0], "fail")

    def test_a_command_matching_another_entry_fails(self):
        run = copy.deepcopy(UV_RUN)
        run["result"]["knownAs"] = None
        self.assertEqual(check.compare(script(UV_RUN), run)[0], "fail")

    def test_main_commands_only_ignores_the_toolchain(self):
        run = copy.deepcopy(UV_RUN)
        run["result"]["commands"].append({"name": "pip", "path": ".local/share/x/bin/pip"})
        self.assertEqual(check.compare(script(UV_RUN), run)[0], "changed")
        self.assertEqual(check.compare(script(UV_RUN, mainCommandsOnly=True), run)[0], "pass")

    def test_no_result_fails_and_no_expectation_is_new(self):
        self.assertEqual(check.compare(script(UV_RUN), {"error": "boom"})[0], "fail")
        self.assertEqual(check.compare({"id": "x"}, UV_RUN)[0], "new")


class Coverage(unittest.TestCase):
    def test_links_without_a_script_are_listed(self):
        index = {"commands": ["astral.sh/uv", "bun.sh/install"],
                 "recipes": {"docker": ["get.docker.com"], "steam": []}}
        out = check.coverage(index, {"uv": UV_RUN, "docker": DOCKER_RUN})
        self.assertEqual(len(out), 1)
        self.assertIn("bun.sh/install", out[0])


class Libraries(unittest.TestCase):
    def test_a_missing_library_file_fails(self):
        fails, skipped = check.libraries([
            {"deb": "libfuse3-3", "want": ["libfuse3.so.3"], "packages": ["fuse-3.18.2"],
             "found": None},
            {"deb": "libgtk-3-0", "want": ["libgtk-3.so.0"], "packages": ["gtk+3"],
             "found": "gtk+3/lib/libgtk-3.so.0"},
            {"deb": "libu2f-udev", "skip": "udev rules only"},
        ])
        self.assertEqual(len(fails), 1)
        self.assertIn("libfuse3.so.3", fails[0])
        self.assertEqual(len(skipped), 1)


if __name__ == "__main__":
    unittest.main()
