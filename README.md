# Diska

Diska is a macOS-first desktop app for disk analysis and safe cleanup.

## Stack

- Tauri 2 desktop shell
- Rust scanner and cleanup core
- Vanilla web frontend

## Features in v1

- Full-disk or custom-path scans
- Large file and top-directory analysis
- Exact duplicate file detection
- Conservative cleanup suggestions
- Trash-based cleanup history
- AI assistant interface reserved for future providers

## Run

```bash
cd /Users/zhangbolin/vibe-coding/diska
npm install
source "$HOME/.cargo/env"
npm run tauri dev
```
