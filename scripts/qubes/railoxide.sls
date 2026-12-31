# Run in dom0. See docs/qubes-os.md before applying.
{% set template = 'railoxide-debian' %}
{% set wallet = 'railoxide' %}

# Never adopt an existing qube. Tags let a failed install resume after creation.
railoxide-check-names:
  test.fail_without_changes:
    - name: Choose unused qube names for the RailOxide installation.
    - onlyif: |
        (qvm-check -q {{ wallet }} && ! qvm-tags {{ wallet }} list railoxide-wallet) ||
        (qvm-check -q {{ template }} && ! qvm-tags {{ template }} list railoxide-template)

railoxide-clone:
  cmd.run:
    - name: |
        qvm-check --template debian-13-xfce &&
        qvm-clone debian-13-xfce {{ template }} &&
        qvm-tags {{ template }} add railoxide-template
    - unless: qvm-tags {{ template }} list railoxide-template
    - require:
      - test: railoxide-check-names

railoxide-flatpak:
  cmd.run:
    - name: |
        qvm-run -p --user root {{ template }} 'apt-get update -o APT::Update::Error-Mode=any &&
          DEBIAN_FRONTEND=noninteractive apt-get install -y flatpak' >/dev/null 2>&1 &&
        qvm-shutdown --wait {{ template }} &&
        qvm-tags {{ template }} add railoxide-flatpak-ready
    - unless: qvm-tags {{ template }} list railoxide-flatpak-ready
    - require:
      - cmd: railoxide-clone

railoxide-create:
  cmd.run:
    - name: |
        qvm-create --class AppVM --label purple --template {{ template }} --property netvm=sys-firewall {{ wallet }} &&
        qvm-tags {{ wallet }} add railoxide-wallet
    - unless: qvm-tags {{ wallet }} list railoxide-wallet
    - require:
      - cmd: railoxide-flatpak

railoxide-storage:
  cmd.run:
    - name: qvm-volume resize {{ wallet }}:private 16GiB
    - unless: test "$(qvm-volume info {{ wallet }}:private size)" -ge 17179869184
    - require:
      - cmd: railoxide-create

railoxide-install:
  cmd.run:
    - name: |
        test "$(qvm-prefs {{ wallet }} template)" = {{ template }} &&
        qvm-run -p {{ wallet }} '
          app=io.github.triamazikamno.RailOxide
          if ! flatpak info --user "$app" >/dev/null 2>&1; then
            flatpak install --user --noninteractive -y https://triamazikamno.github.io/railoxide/flatpak/RailOxide-NoHardware.flatpakref || exit 1
          fi
          flatpak info --user "$app//stable-no-hardware"
        ' >/dev/null 2>&1 &&
        qvm-tags {{ wallet }} add railoxide-installed
    - unless: qvm-tags {{ wallet }} list railoxide-installed
    - require:
      - cmd: railoxide-storage
