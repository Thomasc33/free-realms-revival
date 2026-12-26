# Hetzner

Read [Rent a server for your realm](README.md) first and do its steps 1 to 3.

> **Not tested at this provider yet.** The steps and names come from its documentation, looked up on 23 December 2026.
> If something looks different there, please [tell us](https://github.com/Thomasc33/free-realms-revival/issues).

**Choose:** CX23 (2 processors, 4 GB). **Price:** €5.99 per month with its internet address, without tax. If CX23 is sold out,
as it was when we looked, try another place, or look at the "Regular Performance" types: they cost much more, so
[DigitalOcean](DigitalOcean.md) may be cheaper then. Do not choose CAX: those are ARM, which nobody has tried yet.
([Hetzner's prices](https://www.hetzner.com/cloud/cost-optimized), 23 December 2026)

## Make the computer

1. Make an account at [console.hetzner.com](https://console.hetzner.com), and in it a project named `free-realms`.
2. Open **Firewalls** and create one with these incoming rules. Remove the others.

   | Protocol | Port | Who |
   |---|---|---|
   | UDP | 20041-20042 | Any IPv4 |
   | TCP | 20043 | Any IPv4 |
   | TCP | 17782 | Any IPv4 |
   | TCP | 22 | your own home address ([what is it?](https://checkip.amazonaws.com)) |

3. Open **Servers** and choose **Add Server**:
   - Location: near your players. Image: **Ubuntu 24.04**. Type: **CX23**.
   - Networking: keep **Public IPv4**.
   - SSH keys: add the public line of your key.
   - Firewalls: the one you made.
   - Cloud config: paste all of [cloud-init.yaml](../../packaging/cloud/cloud-init.yaml).
4. Create it, and copy its IPv4 address.

Go on with [step 5](README.md#5-start-your-realm). Sign in as `root`.

## Budget alert

In the console, open **Usage** and set an e-mail alert for your project, for example at €10.

## Delete everything

1. **Servers** > your server > **Delete**. Also delete its snapshots, if you made any.
2. **Primary IPs** (or Floating IPs): delete what is left. Each one costs money.
3. Delete the project.
