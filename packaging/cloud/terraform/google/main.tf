# One small Google Compute Engine computer for a Free Realms Revival server. docs/hosting/Google-Cloud.md is the guide.
terraform {
  required_version = ">= 1.9"
  required_providers {
    google = {
      source  = "hashicorp/google"
      version = "~> 7.0"
    }
  }
}

variable "project" {
  description = "Your Google Cloud project ID."
  type        = string
}

variable "zone" {
  description = "The zone closest to your players, for example us-central1-a or europe-west3-a."
  type        = string
}

variable "server_name" {
  description = "What your server is called."
  type        = string
  default     = "My Realm"
  validation {
    condition     = can(regex("^[A-Za-z0-9][A-Za-z0-9 '!?.,()_-]{1,30}[A-Za-z0-9!?.)]$", var.server_name))
    error_message = "Use 3 to 32 plain letters, digits, spaces and simple punctuation."
  }
}

variable "my_ip" {
  description = "Your home internet address: only it can reach SSH. Empty closes SSH for everyone."
  type        = string
  default     = ""
  validation {
    condition     = var.my_ip == "" || (can(cidrhost("${var.my_ip}/32", 0)) && !startswith(var.my_ip, "0."))
    error_message = "One IPv4 address, like 203.0.113.7, without a slash."
  }
}

variable "ssh_public_key_file" {
  description = "Your PUBLIC key file, the one that ends in .pub."
  type        = string
  default     = "~/.ssh/id_ed25519.pub"
  validation {
    condition     = endswith(var.ssh_public_key_file, ".pub")
    error_message = "Name the .pub file. The private key must never leave your computer."
  }
}

variable "machine_type" {
  description = "An x86-64 type with 2 GB of memory or more."
  type        = string
  default     = "e2-small"
}

locals {
  region = join("-", slice(split("-", var.zone), 0, 2))
}

provider "google" {
  project = var.project
  region  = local.region
  zone    = var.zone
}

# Its own network: the project's "default" one lets the whole internet try SSH.
resource "google_compute_network" "server" {
  name                    = "free-realms"
  auto_create_subnetworks = false
}

resource "google_compute_subnetwork" "server" {
  name          = "free-realms"
  network       = google_compute_network.server.id
  ip_cidr_range = "10.20.0.0/28"
}

resource "google_compute_firewall" "players" {
  name          = "free-realms-players"
  network       = google_compute_network.server.id
  source_ranges = ["0.0.0.0/0"]
  allow {
    protocol = "udp"
    ports    = ["20041-20042"]
  }
  allow {
    protocol = "tcp"
    ports    = ["17782", "20043"]
  }
}

resource "google_compute_firewall" "ssh" {
  count         = var.my_ip == "" ? 0 : 1
  name          = "free-realms-ssh"
  network       = google_compute_network.server.id
  source_ranges = ["${var.my_ip}/32"]
  allow {
    protocol = "tcp"
    ports    = ["22"]
  }
}

# The address stays the same when the computer stops and starts.
resource "google_compute_address" "server" {
  name = "free-realms"
}

resource "google_compute_instance" "server" {
  name         = "free-realms-server"
  machine_type = var.machine_type
  # Another machine_type switches the computer off for a minute and keeps its disk.
  allow_stopping_for_update = true

  boot_disk {
    initialize_params {
      image = "ubuntu-os-cloud/ubuntu-2404-lts-amd64"
      size  = 20
      type  = "pd-balanced"
    }
  }

  network_interface {
    subnetwork = google_compute_subnetwork.server.id
    access_config {
      nat_ip = google_compute_address.server.address
    }
  }

  # No service account: a break-in on the server gets no rights in your Google project.
  metadata = {
    block-project-ssh-keys = "true"
    enable-oslogin         = "false"
    ssh-keys               = "ubuntu:${trimspace(file(pathexpand(var.ssh_public_key_file)))}"
    # The same file as for pasting; it holds no secrets.
    user-data = replace(file("${path.module}/../../cloud-init.yaml"), "\"My Realm\"", jsonencode(var.server_name))
  }

  shielded_instance_config {
    enable_secure_boot = true
  }

  # This computer holds your players. Terraform stops with an error before it would delete or replace it, whatever
  # the reason: another region or zone, a newer version of this file. "Delete everything" in the guide says how to allow it.
  # A newer Ubuntu image or setup file is only for a new computer, so it is ignored.
  lifecycle {
    prevent_destroy = true
    ignore_changes  = [boot_disk[0].initialize_params[0].image, metadata["user-data"]]
  }
}

output "address" {
  value = google_compute_address.server.address
}

output "ssh" {
  value = "ssh ubuntu@${google_compute_address.server.address}"
}
