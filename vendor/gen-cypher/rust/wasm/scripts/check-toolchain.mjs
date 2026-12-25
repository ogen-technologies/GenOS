#!/usr/bin/env node
import { requireTools } from './toolchain.mjs';

try { await requireTools(); }
catch (error) { console.error(error.message); process.exitCode = 1; }
