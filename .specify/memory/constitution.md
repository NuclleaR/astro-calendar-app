<!--
Sync Impact Report
- Version change: template (unversioned) → 1.0.0
- Modified principles:
  - [PRINCIPLE_1_NAME] → I. Test-First (NON-NEGOTIABLE)
  - [PRINCIPLE_2_NAME] → II. Simplicity and Minimal Dependencies (NON-NEGOTIABLE)
- Added sections: Platform and Scope; Development Workflow and Quality Gates; Governance (filled)
- Removed sections: template slots for principles 3–5 (the owner chose two principles)
- Templates: none modified; plan, spec and tasks templates read this file at runtime
- Deferred TODOs: none
- Open for the first /speckit-plan: tech stack and supported desktop operating systems
-->

# Astro Calendar Constitution

## Core Principles

### I. Test-First (NON-NEGOTIABLE)

Every change in behaviour MUST follow the Red-Green-Refactor cycle:

- An automated test for the behaviour MUST be written first, run, and seen to fail for the
  expected reason.
- Only then MUST the minimum code that makes the test pass be written.
- Refactoring MUST happen only while all tests are green.
- A bug fix MUST start with a test that reproduces the bug.
- In `tasks.md`, each test task MUST come before the implementation task it covers.
- A task MUST NOT be marked done until its tests pass and the full test suite is green.

Rationale: a test that never failed proves nothing. Writing it first keeps the code testable
and the scope honest.

### II. Simplicity and Minimal Dependencies (NON-NEGOTIABLE)

- Code MUST implement only what the current spec requires (YAGNI). Speculative abstractions,
  configuration options and extension points MUST NOT be added.
- The language's standard library and the platform's built-in facilities MUST be preferred over
  a third-party package when they are adequate.
- Every new dependency, framework, build tool or external service MUST receive the owner's
  explicit approval before it is added. `plan.md` MUST name each one and state why a built-in
  alternative is not enough.
- Any extra complexity that the Constitution Check flags MUST be recorded in `plan.md` under
  Complexity Tracking with its justification and the owner's approval, or be removed.

Rationale: a small project stays maintainable only when every moving part was chosen on
purpose.

## Platform and Scope

- Astro Calendar is a general-purpose desktop calendar application.
- The name carries no domain meaning. It does not imply astronomy, astrology or the Astro web
  framework, and specs MUST NOT assume any of them.
- Desktop is the only target platform. Adding web, mobile or another platform requires a
  constitution amendment.
- This constitution does not fix the language, UI toolkit, build tooling or supported operating
  systems. `/speckit-plan` proposes them, and the owner approves them under Principle II.

## Development Workflow and Quality Gates

- Features follow the Spec Kit flow: `/speckit-specify` → `/speckit-plan` → `/speckit-tasks` →
  `/speckit-implement`.
- The Constitution Check in `plan.md` MUST pass before Phase 0 research and again after
  Phase 1 design. Its gates are:
  - **Test-First**: the plan states how each user story is tested, and the task order puts
    tests before implementation.
  - **Simplicity**: every dependency, tool and service in the plan is listed with the owner's
    approval, and every component traces back to a requirement in the spec.
- A failed Test-First gate has no exceptions: the plan MUST be fixed. A failed Simplicity gate
  MUST be fixed or justified in Complexity Tracking with the owner's approval.

## Governance

- This constitution governs every spec, plan, task list and line of code in this repository.
  Where any of them conflicts with it, the constitution wins.
- Amendments are made only through `/speckit-constitution` and take effect after the owner
  approves them. Each amendment updates the version and the Last Amended date.
- Versioning follows semantic versioning:
  - MAJOR: a principle is removed or redefined in a backward-incompatible way.
  - MINOR: a principle or section is added, or guidance is materially expanded.
  - PATCH: clarifications, wording and typo fixes.
- Compliance review: every `/speckit-plan` runs the Constitution Check, and `/speckit-analyze`
  reports every conflict with this constitution as a critical finding.

**Version**: 1.0.0 | **Ratified**: 2026-11-30 | **Last Amended**: 2026-11-30
