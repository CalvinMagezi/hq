**Infrastructure helpers get two ready-made host lists and a plan-only command policy.** When a helper
asks for an Azure or Terraform host, the card now offers "allow `azure-dev` for this repository" (Azure
sign-in and management) or "allow `terraform`" (provider registry and releases) instead of one card per
host. A new `cloud-plan` command policy lets a helper run `terraform plan`, `az ... show/list`,
`gh pr view` and `kubectl get pods` without asking, and refuses `terraform apply`, secret dumps, logins,
`gh pr merge` and `kubectl apply`. Anything else it does not list still goes to you. Pick it with
`policy: cloud-plan` when you start the helper.
