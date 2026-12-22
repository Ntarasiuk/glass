---
path: /guides/skydive-codex-remote
title: How to use Skydive and Codex from an iPad, iPhone or Android device
label: Skydive and Codex from a tablet or phone
description: Use Skydive and Codex on your Mac or PC from an iPad, iPhone or Android device, in a browser. No MCP setup, and it works with the screen blanked.
order: 7
---

# How to use Skydive and Codex from a tablet or phone

**Short answer:** Skydive, OpenAI's computer use, runs in the ChatGPT desktop app, so it needs a Mac or a Windows PC. Leave that computer at home, install **Glass** on it, and open it in the browser on your iPad, iPhone or Android device. You see the real desktop, ask Skydive or Codex for what you want, and watch it work. There's no MCP server to set up: it's the same app, used from somewhere else.

## What you need

- **The computer:** the ChatGPT desktop app with Skydive. OpenAI asks for macOS 26 or later on a Mac; Windows works too. Skydive depends on your plan and region: see [OpenAI's help page](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac), checked December 2026.
- **The device in your hand:** a modern browser. Nothing to install.

## Set it up

1. **At the computer, set up Skydive once.** Open ChatGPT, choose Skydive and allow the permissions it asks for.
2. **Install Glass there:** `curl -fsSL glassdesk.dev | sh` on a Mac, `irm glassdesk.dev | iex` in PowerShell on Windows.
3. **Open the computer on your tablet or phone:** with your account at [glassdesk.dev/computers](/computers), a one-time link from `glass link`, or [Tailscale](/tailscale).
4. **Open ChatGPT on the desktop you see** and ask. Tap the message box and the on-screen keyboard comes up.

To talk instead of typing, turn on the microphone in Glass's toolbar. It reaches the computer as a microphone its apps can use.

## Staying in charge

- **Take over** by moving the pointer, and **stop** with Skydive's own Stop button. OpenAI says some actions may finish after you take over.
- **Pause and Stop in Glass's agent banner don't apply.** They're for agents that work through Glass (`glass mcp`). Skydive and Codex are apps on the computer, with their own controls and their own confirmations.

## Keeping it private at the computer

Glass's **privacy screen** (… › Privacy screen) blanks the computer's own display and ignores its keyboard and mouse while you're connected. Skydive and Codex can still click and type; someone standing at the computer can't.

With Skydive listening through the computer's own microphone, anyone in the room can still talk to it. Type your requests, or use your device's microphone.

## Skydive, Codex or an agent through Glass?

| | Skydive or Codex, viewed with Glass | An agent through `glass mcp` |
|---|---|---|
| Setup | None beyond the app | Add Glass to Claude Code, Codex, Cursor or another MCP client |
| Where it runs | On the computer you're viewing | Anywhere that can reach your computers |
| Which computers it uses | That one | Any of yours running Glass |
| Pause, stop and approve | In the app | In Glass, from any device or a notification |

You can use both. [How agents work through Glass](/docs#let-an-ai-agent-use-your-computer). To talk to Codex from the viewer without opening the app, [chat with it there](/docs#chat-with-claude-code-or-codex).

## Questions

### Can I use Skydive on Android or iPad?

Skydive runs in the ChatGPT desktop app for Mac and Windows. With Glass you can use that app from a browser on Android, iPad or iPhone, while it works on your computer.

### Does it keep working when I disconnect?

Glass doesn't stop anything on the computer when you leave. The computer does have to stay awake and unlocked for an app to use its screen.

### Is Glass made by OpenAI?

No. Glass is a free, open-source remote desktop and isn't affiliated with OpenAI.
