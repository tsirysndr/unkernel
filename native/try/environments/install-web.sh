#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run inside a disposable Debian arm64 image root.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update --error-on=any
apt-get install -y --no-install-recommends php-cli composer php-curl php-mbstring php-xml php-zip php-sqlite3 sqlite3 rails ruby-sqlite3 ruby-bundler puma unzip
dest=/home/user/projects
mkdir -p "$dest"
cd "$dest"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Composer installs project code and runs recipes as an unprivileged build user.
chown user "$work"
runuser -u user -- env HOME="$work" composer create-project --prefer-dist --no-interaction --no-scripts laravel/laravel "$work/laravel" v13.11.0
runuser -u user -- env HOME="$work" composer create-project --prefer-dist --no-interaction symfony/skeleton "$work/symfony" v7.4.99
runuser -u user -- env HOME="$work" composer --working-dir="$work/symfony" require --no-interaction symfony/orm-pack
cat > "$work/symfony/src/Controller/HomeController.php" <<'PHP'
<?php
namespace App\Controller;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\Routing\Attribute\Route;
final class HomeController {
    #[Route('/', name: 'home')]
    public function index(): Response {
        return new Response('<h1>Welcome to Symfony</h1><p>Edit src/Controller/HomeController.php to get started.</p>');
    }
}
PHP
echo 'DATABASE_URL="sqlite:///%kernel.project_dir%/var/app.db"' >> "$work/symfony/.env"
rm -f "$work/laravel/.env" "$work/symfony/.env.local" "$work/symfony/.env.local.php"
rm -rf "$work/symfony/var/cache" "$work/symfony/.git" "$work/laravel/.git"
mv "$work/laravel" "$work/symfony" "$dest/"
rails new rails_app --minimal --skip-bundle --skip-git --skip-docker --skip-dev-gems --skip-bootsnap --skip-asset-pipeline --quiet
mv rails_app rails
cd rails
printf '%s\n' 'source "https://rubygems.org"' 'gem "rails", "~> 7.2"' 'gem "puma"' 'gem "sqlite3"' > Gemfile
bundle install --local
rm -f config/master.key config/credentials.yml.enc tmp/local_secret.txt
# Generate each project's runtime secrets only after the sandbox is created.
chown -R user: "$dest"
