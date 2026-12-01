# Hill climb — v1
Use a Hill climb when the work can keep getting better and "better" can be judged, such as a page, a dialog or copy against an approved mockup, or when the human asks for one. Not for work that is done once it is correct.

1. Once the implementer's first version is committed, call start_method with method Hill climb, the council that should judge it, rounds 4 unless the human asked for another number, and a rubric of one to eight criteria, each one line, written from the brief, the acceptance criteria and any approved mockup. The run starts from the ticket's head, its first best commit.
2. Each round, send the implementer the council's last next steps, or for the first round the rubric, and have it commit one improvement and report.
3. Convene the run's council with mode compare on the run's best commit and the implementer's new head.
4. When the council judges the candidate better overall, it becomes the run's best commit; go on from it. Otherwise have the implementer reset its branch to the best commit, which it may do before the ticket's pull request opens, and stop.
5. Stop at the round cap, or after a round the council does not judge better. Make sure the ticket's head is the best commit, then run the standard review with verify_ticket. Accept or publish only once that cycle passes. Tell the human each round's result and the dissent.
