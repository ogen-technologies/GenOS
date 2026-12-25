#!/usr/bin/env python3
"""Detached, fixed-dispatch workbench owner. No shell commands accepted."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'scripts'))
from device_support.lab_jobs import execute

if __name__=='__main__':
    if len(sys.argv)!=2:
        raise SystemExit('One private job manifest is required')
    raise SystemExit(execute(Path(sys.argv[1])))
