# One small Amazon EC2 computer for a Free Realms Revival server. docs/hosting/AWS.md is the guide.
terraform {
  required_version = ">= 1.9"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.0"
    }
  }
}

variable "region" {
  description = "The AWS region closest to your players, for example us-east-1 or eu-central-1."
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

variable "instance_type" {
  description = "An x86-64 type with 2 GB of memory or more."
  type        = string
  default     = "t3.small"
}

provider "aws" {
  region = var.region
}

data "aws_vpc" "default" {
  default = true
}

data "aws_ssm_parameter" "ubuntu" {
  name = "/aws/service/canonical/ubuntu/server/24.04/stable/current/amd64/hvm/ebs-gp3/ami-id"
}

resource "aws_key_pair" "owner" {
  key_name_prefix = "free-realms-"
  public_key      = trimspace(file(pathexpand(var.ssh_public_key_file)))
}

resource "aws_security_group" "server" {
  name_prefix = "free-realms-"
  description = "Free Realms Revival: the game ports, and SSH for the owner"
  vpc_id      = data.aws_vpc.default.id
}

resource "aws_vpc_security_group_ingress_rule" "game" {
  security_group_id = aws_security_group.server.id
  description       = "Game and login"
  ip_protocol       = "udp"
  from_port         = 20041
  to_port           = 20042
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_ingress_rule" "accounts" {
  security_group_id = aws_security_group.server.id
  description       = "Accounts"
  ip_protocol       = "tcp"
  from_port         = 20043
  to_port           = 20043
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_ingress_rule" "cards" {
  security_group_id = aws_security_group.server.id
  description       = "Card game"
  ip_protocol       = "tcp"
  from_port         = 17782
  to_port           = 17782
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_ingress_rule" "ssh" {
  count             = var.my_ip == "" ? 0 : 1
  security_group_id = aws_security_group.server.id
  description       = "SSH for the owner"
  ip_protocol       = "tcp"
  from_port         = 22
  to_port           = 22
  cidr_ipv4         = "${var.my_ip}/32"
}

resource "aws_vpc_security_group_egress_rule" "all" {
  security_group_id = aws_security_group.server.id
  ip_protocol       = "-1"
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_instance" "server" {
  ami                    = nonsensitive(data.aws_ssm_parameter.ubuntu.value)
  instance_type          = var.instance_type
  key_name               = aws_key_pair.owner.key_name
  vpc_security_group_ids = [aws_security_group.server.id]
  # The same file as for pasting; it holds no secrets.
  user_data = replace(file("${path.module}/../../cloud-init.yaml"), "\"My Realm\"", jsonencode(var.server_name))

  metadata_options {
    http_tokens                 = "required"
    http_put_response_hop_limit = 1
  }

  # Never a surprise bill for a busy processor.
  credit_specification {
    cpu_credits = "standard"
  }

  root_block_device {
    volume_type = "gp3"
    volume_size = 20
    encrypted   = true
  }

  tags = { Name = "free-realms-server" }

  # This computer holds your players. Terraform stops with an error before it would delete or replace it, whatever
  # the reason: another region or zone, a newer version of this file. "Delete everything" in the guide says how to allow it.
  # A newer Ubuntu image or setup file and another SSH key are only for a new computer, so they are ignored.
  lifecycle {
    prevent_destroy = true
    ignore_changes  = [ami, key_name, user_data]
  }
}

# The address stays the same when the computer stops and starts.
resource "aws_eip" "server" {
  instance = aws_instance.server.id
  domain   = "vpc"
  tags     = { Name = "free-realms-server" }
}

output "address" {
  value = aws_eip.server.public_ip
}

output "ssh" {
  value = "ssh ubuntu@${aws_eip.server.public_ip}"
}
