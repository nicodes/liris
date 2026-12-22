import json
import os
import shlex
import sys
import unittest
from itertools import chain
from pathlib import Path
from unittest.mock import patch


sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "docs-src"))
import commands


def example_invocations(example):
    # Split shell snippets at command boundaries without evaluating them.
    separators = "();|&\n"
    lexer = shlex.shlex(example.replace("\\\n", ""), posix=True, punctuation_chars=separators)
    lexer.whitespace_split = True
    lexer.whitespace = " \t\r"
    argv = []
    for token in chain(lexer, ("\n",)):
        if token and not token.strip(separators):
            if len(argv) >= 3 and argv[0] == "liris":
                yield argv[1:]
            argv = []
        else:
            argv.append(token)


class CatalogTests(unittest.TestCase):
    def setUp(self):
        self.limit = 3
        self.rows = [self.row(workspace) for workspace in commands.WORKSPACES]
        self.rows[1]["description"]["options"][0]["required"] = False
        last_row = self.rows[-1]
        last_row["syntax"] = "liris video read-handoff PROJECT --if-revision N"
        last_row["description"]["syntax"] = last_row["syntax"]
        self.help_by_workspace = {row["workspace"]: {row["verb"]: row["syntax"]} for row in self.rows}
        self.positions = []

    def row(self, workspace):
        verb = "read-handoff"
        example = f"liris {workspace} {verb} project.json --if-revision 3"
        return {
            "workspace": workspace,
            "verb": verb,
            "syntax": "",
            "example": example,
            "description": {
                "verb": verb,
                "syntax": "",
                "examples": [example, f"echo 'Read the handoff'\n{example}"],
                "arguments": [{"name": "file", "type": "project-file", "required": True}],
                "options": [{"name": "--if-revision", "type": "integer", "required": True, "minimum": 0}],
                "read_only": True,
                "behavior": "Read the current local project handoff note. Review the returned JSON.",
            },
        }

    def read_json(self, _binary, *args):
        if args == ("commands", "--help"):
            return {"schema_version": 1, "workspaces": list(commands.WORKSPACES), "max_limit": self.limit}
        if args[1] == "help":
            return {"commands": self.help_by_workspace[args[0]]}

        self.assertEqual(args[:5], ("commands", "--details", "--limit", str(self.limit), "--offset"))
        offset = int(args[5])
        self.positions.append(offset)
        rows = self.rows[offset:offset + self.limit]
        end = offset + len(rows)
        return {
            "schema_version": 1,
            "workspaces": list(commands.WORKSPACES),
            "workspace": None,
            "query": None,
            "limit": self.limit,
            "offset": offset,
            "total": len(commands.WORKSPACES),
            "count": len(rows),
            "next_offset": end if end < len(commands.WORKSPACES) else None,
            "commands": rows,
        }

    def test_catalog_preserves_cli_data_and_normalizes_usage(self):
        with patch.object(commands, "_read_json", side_effect=self.read_json):
            entries = commands.catalog(Path("liris"))

        self.assertEqual(self.positions, [0, 3, 6])
        self.assertEqual([entry["workspace"] for entry in entries], list(commands.WORKSPACES))
        self.assertEqual(entries[0]["usage"], "liris audio read-handoff FILE --if-revision N")
        self.assertEqual(entries[1]["usage"], "liris canvas read-handoff FILE [--if-revision N]")
        self.assertEqual(entries[-1]["usage"], self.rows[-1]["syntax"])
        self.assertEqual(entries[0]["summary"], "Read the current local project handoff note.")
        self.assertIs(entries[0]["read_only"], True)
        self.assertEqual(entries[0]["revision_guard"], "required")
        self.assertEqual(entries[0]["options"][0]["minimum"], 0)
        for entry, row in zip(entries, self.rows):
            self.assertEqual(entry["examples"], row["description"]["examples"])
            self.assertEqual(entry["description"], row["description"])

    def test_catalog_rejects_a_missing_command(self):
        self.rows = self.rows[:-1]
        with patch.object(commands, "_read_json", side_effect=self.read_json):
            with self.assertRaisesRegex(ValueError, "count at offset 6"):
                commands.catalog(Path("liris"))

    def test_catalog_rejects_a_stale_description(self):
        self.rows[2]["description"]["syntax"] = "STALE"
        with patch.object(commands, "_read_json", side_effect=self.read_json):
            with self.assertRaisesRegex(ValueError, "disagree for liris docs read-handoff"):
                commands.catalog(Path("liris"))


@unittest.skipUnless(os.environ.get("LIRIS_DOCS_BINARY"), "set LIRIS_DOCS_BINARY to check the CLI")
class LiveCatalogTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.binary = Path(os.environ["LIRIS_DOCS_BINARY"]).resolve()
        cls.entries = commands.catalog(cls.binary)
        cls.by_command = {(entry["workspace"], entry["verb"]): entry for entry in cls.entries}

    def test_every_description_matches_the_cli(self):
        for entry in self.entries:
            workspace, verb = entry["workspace"], entry["verb"]
            with self.subTest(workspace=workspace, verb=verb):
                self.assertEqual(entry["description"], commands._read_json(self.binary, workspace, "describe", verb))
        self.assertEqual(self.entries, commands.catalog(self.binary))
        json.dumps(self.entries, allow_nan=False)

    def test_examples_include_required_options(self):
        required_by_command = {}
        for key, entry in self.by_command.items():
            required = {option["name"] for option in entry["options"] if option["required"]}
            if entry["revision_guard"] == "required":
                required.add("--if-revision")
            required_by_command[key] = required

        for key, entry in self.by_command.items():
            mentioned = set()
            for example in entry["examples"]:
                for workspace, verb, *args in example_invocations(example):
                    target = (workspace, verb)
                    mentioned.add(target)
                    with self.subTest(documented=key, target=target, example=example):
                        if workspace in commands.WORKSPACES:
                            self.assertIn(target, required_by_command)
                            self.assertEqual(required_by_command[target] - set(args), set())
            with self.subTest(documented=key):
                self.assertIn(key, mentioned)

    def test_indd_rendition_requires_only_source_graphic_and_output(self):
        entry = self.by_command[("canvas", "export-indd-rendition")]
        self.assertEqual(entry["usage"], "liris canvas export-indd-rendition INPUT|- GRAPHIC_UID OUTPUT|-")
        self.assertEqual([argument["name"] for argument in entry["arguments"]], ["source", "graphic", "output"])
        self.assertEqual(entry["options"], [])
        self.assertIsNone(entry["revision_guard"])

    def test_synopses_include_the_documented_revision_guard(self):
        for key, entry in self.by_command.items():
            with self.subTest(command=key):
                requires_revision = entry["description"].get("requires_revision")
                if requires_revision is not None:
                    for option in entry["options"]:
                        if option["name"] == "--if-revision":
                            self.assertEqual(option["required"], requires_revision)
                if entry["revision_guard"] == "required":
                    self.assertIn("--if-revision", entry["usage"])
                    self.assertNotIn("[--if-revision", entry["usage"])
                elif entry["revision_guard"] == "optional":
                    self.assertIn("[--if-revision", entry["usage"])


if __name__ == "__main__":
    unittest.main()
