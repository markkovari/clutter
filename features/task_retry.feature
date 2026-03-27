Feature: Task retry on failure
  Failed tasks are automatically requeued up to max_attempts times.

  Background:
    Given the control plane is running

  Scenario: Task default max_attempts is 3
    When I create a task without specifying max_attempts
    Then the task has max_attempts=3

  Scenario: Claim increments the attempt counter
    Given a task with max_attempts=3
    When an agent claims the task
    Then the task's attempts field is 1

  Scenario: Failed task is requeued if attempts remain
    Given a task with max_attempts=3 and attempts=1
    When the task fails
    Then the task is requeued to "open" status
    And the task's attempts remain at 1 (preserved for the next claim)

  Scenario: Failed task stays failed when attempts exhausted
    Given a task with max_attempts=3 and attempts=3
    When the task fails
    Then the task remains in "failed" status
    And it is not requeued
