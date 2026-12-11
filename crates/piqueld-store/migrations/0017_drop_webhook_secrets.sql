-- Applications no longer have their own webhook secrets: the GitHub App
-- reports pushes for every repository it is installed on.
DROP TABLE webhook_secrets;
