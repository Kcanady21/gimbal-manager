#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Example vendor installer written for Gimbal Manager's assistant test.
set -e
sudo apt-get install -y redis-server
sudo apt-get install -y mosquitto mosquitto-clients
sudo apt-get install -y postgresql-client-16
sudo apt-get install -y tesseract-ocr tesseract-ocr-eng
sudo apt-get install -y ghostscript poppler-utils
sudo apt-get install -y pandoc graphviz
sudo apt-get install -y mariadb-server
sudo apt-get install -y xvfb
sudo apt-get install -y python3.12 python3.12-venv
sudo apt-get install -y libvips42 libheif1
sudo apt-get install -y libzmq5 libsodium23
sudo apt-get install -y libpq5
sudo apt-get install -y libjemalloc2
sudo usermod -aG docker "$USER"
sudo systemctl enable --now redis-server
curl -fsSL https://example.com/demo -o demo && chmod +x demo
sudo mv demo /usr/local/bin/demo
sudo apt-get install -y acme-vendor-agent
sudo sysctl -w vm.max_map_count=262144
sudo ufw allow 8080/tcp
sudo modprobe v4l2loopback
sudo ldconfig
sudo apt-get autoremove -y
