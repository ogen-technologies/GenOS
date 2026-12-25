"""Deterministic, public typed-command schema; parser remains authoritative."""
import json
from pathlib import Path


def string(maximum):
    return {"type": "string", "maxLength": maximum}


def integer(minimum=1, maximum=4294967295):
    return {"type": "integer", "minimum": minimum, "maximum": maximum}


def enum(*values):
    return {"type": "string", "enum": list(values)}


def obj(properties, required=None):
    return {"type": "object", "additionalProperties": False,
            "properties": properties, "required": list(properties if required is None else required)}


def tagged(op, fields):
    return obj({"op": {"const": op}, **fields})


number = integer(-9223372036854775808, 9223372036854775807)
boolean = {"type": "boolean"}
id = integer()
properties = enum("content", "value", "visible", "enabled", "minimum", "maximum")
scalar = {"oneOf": [{"type": "null"}, boolean, number, string(64)]}
data = {"oneOf": [{"type": "null"}, boolean, number, string(384),
    {"type": "array", "maxItems": 16, "items": {"$ref": "#/$defs/Data"}},
    {"type": "object", "maxProperties": 16, "propertyNames": {"minLength": 1, "maxLength": 48},
     "additionalProperties": {"$ref": "#/$defs/Data"}}]}
bindings = [{"value": {"$ref": "#/$defs/Data"}}, {"source": id},
            {"source": id, "source_path": {"type": "string", "maxLength": 96, "pattern": "^[^.]+(\\.[^.]+){0,7}$"}},
            {"formula": string(192)}, {"millionths": number}]
steps = [tagged("request", {"request": id}), tagged("call", {"controller": id}),
         tagged("navigate", {"page": id}), tagged("delay", {"ms": integer(0, 120000)}),
         tagged("parallel", {"first": id, "second": id})]
for fields in bindings:
    steps += [tagged("set", {"memory": id, **fields}),
              tagged("notify", {"title": string(48), **fields}),
              tagged("if", {**fields, "when_true": id, "when_false": id})]
commands = [tagged("rename", {"name": string(48)}), tagged("version", {"version": integer(1, 18446744073709551615)}),
    tagged("label", {"node": id, "label": string(96)}), tagged("remove", {"node": id}),
    tagged("move", {"node": id, "parent": id}),
    tagged("insert", {"node": id, "parent": id, "component": enum("container", "text", "button", "input", "toggle", "slider", "gauge", "chart", "list", "table"), "label": string(96)}),
    tagged("property", {"node": id, "property": properties, "value": scalar}),
    tagged("action", {"node": id, "action": id}), tagged("page", {"page": id, "root": id, "name": string(48)}),
    tagged("remove-page", {"page": id}), tagged("provider", {"id": id, "name": string(48)})]
for fields in bindings:
    commands += [tagged("binding", {"node": id, "property": properties, **fields})]
for authentication in ["none", "bearer", "basic", "client-certificate"]:
    fields = {"id": id, "provider": id, "name": string(48),
              "transport": enum("http", "websocket", "mqtt311", "mqtt5", "tcp", "modbus-tcp"),
              "host": string(253), "port": integer(1, 65535), "tls": boolean,
              "allow_cleartext": boolean, "authentication": {"const": authentication}}
    if authentication != "none":
        fields["slot"] = integer(1, 65535)
    commands += [tagged("connection", fields)]
request_kinds = [
    {"kind": {"const": "http"}, "method": enum("get", "post", "put", "patch", "delete"), "path": string(253)},
    {"kind": {"const": "websocket"}, "path": string(253), "subscribe": boolean},
    {"kind": {"const": "mqtt"}, "topic": string(253), "qos": integer(0, 2), "subscribe": boolean, "retain": boolean},
    {"kind": {"const": "tcp"}, "framing": {"const": "delimited"}, "delimiter": integer(0, 255)},
    {"kind": {"const": "tcp"}, "framing": {"const": "fixed"}, "length": integer(1, 65535)},
    {"kind": {"const": "tcp"}, "framing": {"const": "length-prefixed"}, "prefix_bytes": enum()},
    {"kind": {"const": "modbus"}, "unit": integer(0, 255), "function": integer(0, 255), "address": integer(0, 65535), "count": integer(1, 65535)}]
request_kinds[5]["prefix_bytes"] = {"type": "integer", "enum": [1, 2, 4]}
request_kinds[5]["little_endian"] = boolean
# Binding is optional and mutually exclusive. Use per-branch oneOf: a missing
# binding is not the same as an explicit null value.
for fields in request_kinds:
    props = {"id": id, "connection": id, "timeout_ms": integer(1, 120000), **fields,
             "output": id, "value": {"$ref": "#/$defs/Data"}, "source": id,
             "source_path": string(96), "formula": string(192), "millionths": number}
    commands += [obj({"op": {"const": "request"}, **props}, ["op", "id", "connection", "timeout_ms", *fields])]
for kind in ["any", "boolean", "integer", "decimal", "text", "array", "object"]:
    initial = {"$ref": "#/$defs/Data"} if kind == "any" else (
        boolean if kind == "boolean" else number if kind == "integer" else string(384) if kind == "text"
        else {"type": kind, **({"maxItems": 16, "items": {"$ref": "#/$defs/Data"}} if kind == "array"
          else {"maxProperties": 16, "additionalProperties": {"$ref": "#/$defs/Data"}})} if kind == "object" or kind == "array"
        else {"type": "null"})
    for init in ([{"initial_millionths": number}] if kind == "decimal" else [{"initial": initial}]):
        commands += [tagged("memory", {"id": id, "provider": id, "name": string(48), "kind": {"const": kind}, "persistent": boolean, **init})]
commands += [tagged("controller", {"id": id, "provider": id, "name": string(48),
    "steps": {"type": "array", "minItems": 1, "maxItems": 16, "items": {"$ref": "#/$defs/Step"}}})]
definitions = {"Data": data, "Step": {"oneOf": steps}, "Command": {"oneOf": commands}}
text = json.dumps(definitions, ensure_ascii=True, separators=(",", ":")) + "\n"
if len(text.encode()) > 28000:
    raise ValueError("static definitions exceed their accounted schema share")
Path(__file__).with_name("commands.json").write_text(text)
