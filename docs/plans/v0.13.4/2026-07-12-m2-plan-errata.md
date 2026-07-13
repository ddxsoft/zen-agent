# v0.13.4 M2 Plan Errata

The implementation plan's Task 3 counter-overflow step is superseded by this rule:

- Do not use SQLite `RAISE()` in a normal `UPDATE` expression.
- Use a guarded update with `counter < 9223372036854775807` and require `rows_affected() == 1` after ensuring the aggregate row exists.
- Treat zero affected rows as counter overflow and return an error so the idempotency insert and both aggregate-scope updates roll back together.
