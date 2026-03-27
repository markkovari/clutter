Feature: Task queue
  The task queue allows users to submit work and agents to pick it up atomically.

  Background:
    Given the control plane is running with an empty store

  Scenario: A created task appears in the open queue
    When I POST /api/tasks with description "implement feature X"
    Then the response contains a non-empty task id
    And GET /api/tasks returns an array containing the task with status "open"

  Scenario: PATCHing a task with a PR URL marks it done
    Given a task "add pagination" exists with status "open"
    When I PATCH /api/tasks/{id} with pr_url "https://github.com/org/repo/pull/42" and branch_name "agent-1/add-pagination"
    Then the task status becomes "done"
    And the task has pr_url "https://github.com/org/repo/pull/42"
    And the task has branch_name "agent-1/add-pagination"

  Scenario: Completing one task does not affect the other
    Given two tasks "task alpha" and "task beta" both open
    When I PATCH "task alpha" as done with a PR URL
    Then GET /api/tasks shows "task alpha" with status "done"
    And "task beta" remains with status "open"

  Scenario: Concurrent task creation produces unique IDs
    Given 10 parallel HTTP clients
    When each client POSTs a different task simultaneously
    Then all 10 responses have non-empty, distinct task IDs

  Scenario: PATCHing a non-existent task ID is a silent no-op
    Given an empty task store
    When I PATCH /api/tasks/nonexistent-id-000 with a pr_url
    Then the response is 200 OK

  Scenario: Full task lifecycle from open to done
    Given a task "lifecycle test" in status "open"
    When agent-1 claims the task
    Then the task status becomes "claimed" with claimed_by "agent-1"
    And agent-2 cannot claim any task
    When agent-1 starts the task
    Then the task status becomes "in_progress"
    When agent-1 completes the task with pr_url "https://github.com/o/r/pull/99"
    Then the task status becomes "done"
    And the task has pr_url "https://github.com/o/r/pull/99"

  Scenario: Failing a task records the reason
    Given a task "doomed task" in status "open"
    When the task is marked failed with reason "timeout after 10m"
    Then the task status becomes "failed"
    And the result field equals "timeout after 10m"
