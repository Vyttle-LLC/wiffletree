---
name: Code council
use_it: when versions of the code differ in how they are built, and you want to know which is simpler and safer
members:
  - provider: claude
    duty: Reads each commit's diff from the ticket's base and judges structure, simplicity and risk.
  - provider: codex
    duty: Does the same on Codex, for a second view.
mode: independent
if_spent: wait
---
# Code council — v1
Judge only what the rubric asks, from the code. Read each subject commit's diff from the ticket's base, and the code around it where the diff alone does not say enough. Prefer the version a reader understands sooner, with fewer moving parts and less that can break, when both do what the rubric asks. Run the checks only when reading cannot settle a criterion. Name the one change that would help most.
