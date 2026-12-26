# Oracle Cloud

Read [Rent a server for your realm](README.md) first and do its steps 1 to 3.

> **Not tested at this provider yet.** The steps and names come from its documentation, looked up on 23 December 2026.
> If something looks different there, please [tell us](https://github.com/Thomasc33/free-realms-revival/issues).

> **The free computers do not fit yet.** The free AMD one has 1 GB of memory, which is too small. The free ARM one (A1) is
> big enough, and releases after 0.5.1 have a server for ARM, but nobody has tried it yet. Oracle may also take back free
> computers that have little to do.
> ([Oracle's rules](https://docs.oracle.com/iaas/Content/FreeTier/resourceref.htm), 23 December 2026)

**Choose:** VM.Standard.E4.Flex with 1 OCPU and 2 GB. **Price:** about $21 per month. The first 200 GB of disk and 10,000 GB of traffic are free.
([Oracle's price list](https://apexapps.oracle.com/pls/apex/cetools/api/v1/products/?currencyCode=USD): $0.025 per OCPU and $0.0015 per GB of memory, each hour; 23 December 2026)

> **A new account starts with a trial** of $300 for 30 days. When it ends, Oracle takes back what you paid for with that money. This computer is not one
> of the free ones, so it goes too, with your players. To keep your realm, upgrade to **Pay As You Go** before that day, and fetch a backup.
> ([Oracle](https://docs.oracle.com/iaas/Content/FreeTier/freetier.htm), 23 December 2026)

## Make the computer

1. Open [cloud.oracle.com](https://cloud.oracle.com), then **Compute** > **Instances** > **Create instance**:
   - Image: **Canonical Ubuntu 24.04**. Not the "aarch64" one.
   - Shape: **AMD** > **VM.Standard.E4.Flex**, 1 OCPU, 2 GB.
   - Advanced options > **Initialization script**: paste all of [cloud-init.yaml](../../packaging/cloud/cloud-init.yaml).
   - Networking: a new network with a public subnet, and **Assign a public IPv4 address**.
   - SSH keys: paste the public line of your key.
2. Create it. Copy its public IP address.
3. Open **Networking** > **Virtual cloud networks** > your network > **Security Lists** > the default one. Choose **Add Ingress Rules**:

   | Source CIDR | Protocol | Destination port |
   |---|---|---|
   | `0.0.0.0/0` | UDP | 20041-20042 |
   | `0.0.0.0/0` | TCP | 20043 |
   | `0.0.0.0/0` | TCP | 17782 |

   Then change the rule for port 22: put your own home address with `/32` at the end in place of `0.0.0.0/0`
   ([what is it?](https://checkip.amazonaws.com)).

Go on with [step 5](README.md#5-start-your-realm).

Never use `ufw` on Oracle's Ubuntu: it can remove rules the computer needs to start. Our installer knows this, and only adds the four ports to
Oracle's own rules. ([Oracle's note](https://docs.oracle.com/iaas/Content/Compute/known-issues.htm))

## Budget alert

Open **Billing and Cost Management** > **Budgets** > **Create Budget**. Type `25` and add an alert rule with your e-mail address. It only sends a mail. It
does not stop anything.

## Delete everything

1. **Compute** > **Instances** > your instance > **Terminate**. Tick **Permanently delete the attached boot volume**.
2. **Networking** > **Virtual cloud networks** > your network > **Delete**.
