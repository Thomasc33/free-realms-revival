# Google Cloud

Read [Rent a server for your realm](README.md) first and do its steps 1 to 3.

> **Not tested at this provider yet.** The steps and names come from its documentation, looked up on 23 December 2026. The
> Terraform files passed `terraform validate`, but nobody has run `terraform apply` with them.
> If something looks different there, please [tell us](https://github.com/Thomasc33/free-realms-revival/issues).

**Choose:** e2-small (2 GB) with a 20 GB balanced disk. **Price:** about $18 per month in Iowa: $12.20 for the computer, $3.65 for its
address, $2 for the disk. Traffic to players costs about $0.12 per GB on top. Ten players for three hours every day would be about $2 to $5.
([e2-small](https://gcloud-compute.com/e2-small.html), [addresses and traffic](https://cloud.google.com/vpc/network-pricing),
[disks](https://cloud.google.com/compute/disks-image-pricing), 23 December 2026)

The free e2-micro has only 1 GB. That is too small.

> **A new account starts with a free trial.** It ends after 90 days, or earlier when the $300 are used up. Then Google stops your server. You have 30
> days to change to a paid account; after that the server and your players are deleted. To keep your realm, choose **Activate** or **Upgrade** in the
> console before that day, and fetch a backup.
> ([Google](https://cloud.google.com/free/docs/free-cloud-features), 23 December 2026)

## First: a project and a budget alert

1. Open [console.cloud.google.com](https://console.cloud.google.com) and make a new project named `free-realms`. Everything goes in there, so you can
   delete it all at once.
2. Open **Billing** > **Budgets & alerts** > **Create budget**. Choose alerts only, and type `25`. It only sends a mail. It does not stop anything.

## Way 1: in the browser

1. **VPC network** > **VPC networks** > **Create**. Name `free-realms`, one subnet near your players with the range `10.20.0.0/28`. Do not
   tick any of the firewall rules it offers. (The network called "default" lets the whole internet try SSH.)
2. **VPC network** > **Firewall** > **Create firewall rule**, twice, both for the network `free-realms` and for **All instances**:

   | Name | From (source IPv4 ranges) | Ports |
   |---|---|---|
   | players | `0.0.0.0/0` | UDP `20041-20042`, TCP `20043,17782` |
   | ssh | your own home address with `/32` at the end ([what is it?](https://checkip.amazonaws.com)) | TCP `22` |

3. **Compute Engine** > **VM instances** > **Create instance**:
   - Zone: in the region of your subnet. Machine: **E2**, **e2-small**.
   - Disk: **Ubuntu 24.04 LTS** for **x86/64**, balanced, 20 GB.
   - Networking: the network `free-realms`. Under **External IPv4 address**, reserve a static one.
   - Security: **No service account**. Under **Manage access**, add your key. Write a space and `ubuntu` at its end in place of the name that is there.
   - Advanced > **Metadata**: add an item with the key `user-data`. As its value, paste all of [cloud-init.yaml](../../packaging/cloud/cloud-init.yaml).
4. Create it, and copy its external IP.

Go on with [step 5](README.md#5-start-your-realm).

## Way 2: Terraform

You need [Terraform](https://developer.hashicorp.com/terraform/install), the [gcloud command line](https://cloud.google.com/sdk/docs/install) and a copy of
this repository. Terraform makes everything from way 1, but not the project and the budget.

```sh
gcloud auth application-default login
gcloud services enable compute.googleapis.com --project YOUR-PROJECT-ID
cd packaging/cloud/terraform/google
terraform init
terraform apply -var project=YOUR-PROJECT-ID -var zone=us-central1-a -var my_ip=YOUR-HOME-ADDRESS -var "server_name=My Realm"
```

Read the list it shows, then type `yes`. SSH is open only for `my_ip`, or for nobody if you leave that out. Keep the file
`terraform.tfstate`: you need it for changes and for deleting. It holds your home address, but no password or key.

Go on with [step 5](README.md#5-start-your-realm).

**Terraform says `Instance cannot be destroyed`?** Good: your change would have deleted the computer with your players. Take the change back. The zone,
for example, cannot be changed later.

## Delete everything

Open **IAM & Admin** > **Settings** > **Shut down**, and type the project's ID. This deletes the whole project, and the costs end. You can also change
`prevent_destroy = true` to `false` in `main.tf` and run `terraform destroy` with the same `-var` words. Both delete your players: fetch a backup first.
