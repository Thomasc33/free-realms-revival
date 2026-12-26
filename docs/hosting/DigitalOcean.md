# DigitalOcean

Read [Rent a server for your realm](README.md) first and do its steps 1 to 3.

> **Not tested at this provider yet.** The steps and names come from its documentation, looked up on 23 December 2026.
> If something looks different there, please [tell us](https://github.com/Thomasc33/free-realms-revival/issues).

**Choose:** a Basic Droplet, Regular, 2 GB with 1 processor. **Price:** $12 per month with its internet address and 2,000 GB of
traffic. Weekly backups of the whole computer cost 20% more.
([DigitalOcean's prices](https://www.digitalocean.com/pricing/droplets), 23 December 2026)

## Make the computer

1. Make an account at [cloud.digitalocean.com](https://cloud.digitalocean.com).
2. Choose **Create** > **Droplets**:
   - Region: near your players. Image: **Ubuntu 24.04**.
   - Size: **Basic**, **Regular**, the $12 one with 2 GB.
   - Authentication: **SSH Key**. Add the public line of your key.
   - **Additional Options** > **Startup scripts**: paste all of
     [cloud-init.yaml](../../packaging/cloud/cloud-init.yaml). You cannot add it later.
3. Create it, and copy its address.
4. Choose **Networking** > **Firewalls** > **Create Firewall** (free). Use these incoming rules, and choose your Droplet at the bottom:

   | Type | Port | Who |
   |---|---|---|
   | Custom UDP | 20041-20042 | All IPv4 |
   | Custom TCP | 20043 | All IPv4 |
   | Custom TCP | 17782 | All IPv4 |
   | SSH, TCP | 22 | only your own home address ([what is it?](https://checkip.amazonaws.com)) |

   Leave the outgoing rules as they are.

Go on with [step 5](README.md#5-start-your-realm). Sign in as `root`.

If you give the Droplet a Reserved IP, name it in step 5: add `--address THAT-ADDRESS`.

## Budget alert

Open **Billing** > **Spend alerts** and set one, for example at $15.

## Delete everything

1. Your Droplet > **Destroy**. Choose to destroy its backups and snapshots too. A Droplet that is only switched off still costs money.
2. **Networking**: delete the firewall, and any Reserved IP. An unused one costs money.
