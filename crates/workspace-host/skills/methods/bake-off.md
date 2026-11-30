# Bake-off — v1
Use a Bake-off when there are real alternatives for the same work and it is worth paying for more than one, such as two designs of a data model, or when the human asks for one. Not for small or obvious work.

1. Before any implementer starts work, call start_method with method Bake-off, the council that should rank the attempts, such as Code council for how code is built or a council that judges what a person sees, rounds 1, and a rubric of one to eight criteria, each one line, written from the brief, the acceptance criteria and any approved mockup.
2. Add attempts with create_attempt: B, then C if a third is worth it. Two attempts are usually enough.
3. Assign an implementer to each attempt with assign_ticket, naming it with attempt and the same instruction. Put attempts on different providers, with provider and a one-line reason, so they do not converge: A on one provider, B on the other.
4. When every attempt's implementer has reported, convene the run's council with mode rank on the attempts' heads, in letter order.
5. Keep the attempt the council ranks first with keep_attempt, unless its dissent names a problem the brief rules out; then keep the next. Tell the human which attempt was kept and why, with the dissent.
6. Send the kept attempt's implementer the council's next steps if they matter, then run the standard review: verify_ticket on the kept attempt once it reports ready_for_testing. Accept or publish only once that cycle passes.
