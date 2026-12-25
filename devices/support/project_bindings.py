"""Public deployment table identity, independent of workstation CA paths."""
from pathlib import Path
import hashlib
import ipaddress
import json


def _read(path, maximum):
    path = Path(path).resolve(strict=True)
    if not path.is_file() or path.stat().st_size > maximum or any(ord(c) < 32 or ord(c) == 127 for c in str(path)):
        raise ValueError('Project public input type, syntax or capacity')
    with path.open('rb') as stream:
        data = stream.read(maximum + 1)
    if len(data) > maximum:
        raise ValueError('Project public input capacity')
    return path, data


def _fields(value, allowed):
    if not isinstance(value, dict) or set(value) - set(allowed):
        raise ValueError('Project public input fields')


def identity(path):
    if path is None:
        return []
    path, data = _read(path, 65536)
    value = json.loads(data)
    _fields(value, ('schema', 'bindings'))
    if type(value.get('schema')) is not int or value['schema'] != 1 or not isinstance(value.get('bindings'), list) or len(value['bindings']) > 32:
        raise ValueError('Project public table schema or capacity')
    result, seen = [], set()
    for item in value['bindings']:
        _fields(item, ('host', 'port', 'ip', 'ca', 'allow_cleartext'))
        host, port, address = item.get('host'), item.get('port'), item.get('ip')
        if not isinstance(host, str) or not host or len(host) > 253 or not host.isascii() or any(not label or len(label) > 63 or label.startswith('-') or label.endswith('-') or any(not (c.isalnum() or c == '-') for c in label) for label in host.split('.')):
            raise ValueError('Project public hostname')
        host = host.lower()
        if type(port) is not int or not 1 <= port <= 65535 or (host, port) in seen:
            raise ValueError('Project public duplicate endpoint or port')
        seen.add((host, port))
        if not isinstance(address, str):
            raise ValueError('Project public IPv4 string required')
        ip = ipaddress.IPv4Address(address)
        if ip.packed[0] == 0 or ip.packed[0] >= 224 or type(item.get('allow_cleartext')) is not bool:
            raise ValueError('Project public unicast IP or cleartext policy')
        ca = item.get('ca')
        if ca is not None and not isinstance(ca, str):
            raise ValueError('Project public CA path')
        root = _read(path.parent / ca, 8192)[1] if ca is not None else None
        if root == b'' or root is None and not item['allow_cleartext']:
            raise ValueError('Project TLS requires its own public CA')
        result.append({'host': host, 'port': port, 'ip': str(ip), 'allow_cleartext': item['allow_cleartext'], 'ca_sha256': hashlib.sha256(root).hexdigest() if root is not None else None})
    return sorted(result, key=lambda row: (row['host'], row['port']))


def fingerprint(path):
    canonical = json.dumps(identity(path), sort_keys=True, separators=(',', ':')).encode('utf-8')
    return hashlib.sha256(canonical).hexdigest()
