"""Validate public production schemas with the installed JSON Schema engine."""
import json
from pathlib import Path
import unittest
from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[3]


class Contract(unittest.TestCase):
    def schema(self, role):
        schema = json.loads((ROOT / f"artifacts/assistant-{role}-schema.json").read_text())
        Draft202012Validator.check_schema(schema)
        return Draft202012Validator(schema)

    def call(self, name, args):
        return {"schema": 1, "kind": "tools", "calls": [
            {"tool": name, "intention": "Selected action", "args": args}]}

    def test_studio_tool_choice_is_generic_but_arguments_are_required(self):
        validator = self.schema("studio")
        self.assertFalse(validator.is_valid({"schema": 1, "kind": "done", "message": "Pretended mutation"}))
        validator.validate(self.call("studio.navigate", {"page": 1}))
        validator.validate(self.call("studio.patch", {"commands": [{"op": "rename", "name": "Supervision"}]}))
        self.assertFalse(validator.is_valid(self.call("studio.navigate", {})))
        self.assertFalse(validator.is_valid(self.call("studio.patch", {"commands": [{"op": "rename"}]})))

    def test_router_cannot_choose_mutation_or_forge_approval(self):
        validator = self.schema("router")
        validator.validate({"schema": 1, "kind": "delegate", "tasks": [
            {"id": 1, "role": "studio", "goal": "Update selected project", "after": []}]})
        self.assertFalse(validator.is_valid(self.call("studio.patch", {"commands": [{"op": "rename", "name": "Unreviewed"}]})))
        forged = self.call("studio.navigate", {"page": 1})
        forged["approved"] = True
        self.assertFalse(validator.is_valid(forged))

    def test_credentials_are_slots_and_protocol_fields_are_distinct(self):
        validator = self.schema("studio")
        command = {"op": "connection", "id": 4, "provider": 3, "name": "API",
                   "transport": "http", "host": "api.example.test", "port": 443,
                   "tls": True, "allow_cleartext": False, "authentication": "bearer", "slot": 2}
        validator.validate(self.call("studio.patch", {"commands": [command]}))
        command["token"] = "not-a-real-secret"
        self.assertFalse(validator.is_valid(self.call("studio.patch", {"commands": [command]})))


if __name__ == "__main__":
    unittest.main()
