# Optional. Prepare the browser qube first as described in docs/qubes-os.md.
{% set wallet = 'railoxide' %}
{% set browser = 'dapps' %}
{% set policy = '/etc/qubes/policy.d/30-railoxide.policy' %}
{% set rule = 'qubes.ConnectTCP +43110 ' ~ browser ~ ' ' ~ wallet ~ ' allow' %}
{% set unit -%}
[Unit]
Description=Forward the local RailOxide gateway to the wallet qube

[Service]
ExecStart=/usr/bin/socat TCP4-LISTEN:43110,bind=127.0.0.1,reuseaddr,fork "EXEC:qrexec-client-vm {{ wallet }} qubes.ConnectTCP+43110"
Restart=on-failure

[Install]
WantedBy=default.target
{%- endset %}

railoxide-check-browser:
  test.fail_without_changes:
    - name: Check both AppVM names and the existing RailOxide policy.
    - onlyif: |
        test {{ browser }} = {{ wallet }} ||
        test "$(qvm-prefs {{ browser }} klass)" != AppVM ||
        test "$(qvm-prefs {{ wallet }} klass)" != AppVM ||
        test -L {{ policy }} ||
        (test -e {{ policy }} && ! echo '{{ rule }}' | cmp -s - {{ policy }})

railoxide-forwarder:
  cmd.run:
    # Keep the unit on stdin separate from the remote shell script.
    - name: |
        qvm-run -p --no-shell {{ browser }} /bin/sh -c '
          set -eu
          command -v socat
          command -v qrexec-client-vm
          mkdir -p ~/.config/systemd/user
          cd ~/.config/systemd/user
          unit=railoxide-gateway.service
          if test -e "$unit"; then
            cmp -s - "$unit"
          else
            cat > "$unit"
          fi
          systemctl --user daemon-reload
          systemctl --user enable --now "$unit"
          systemctl --user is-active "$unit"
        ' >/dev/null 2>&1 <<'UNIT'
        {{ unit | indent(8) }}
        UNIT
    - unless: |
        qvm-run -p --no-shell --no-autostart {{ browser }} /bin/sh -c '
          unit=railoxide-gateway.service
          cmp -s - ~/.config/systemd/user/"$unit" &&
          systemctl --user is-enabled "$unit" &&
          systemctl --user is-active "$unit"
        ' >/dev/null 2>&1 <<'UNIT'
        {{ unit | indent(8) }}
        UNIT
    - require:
      - test: railoxide-check-browser

railoxide-policy:
  file.managed:
    - name: {{ policy }}
    - contents: {{ rule }}
    - replace: false
    - require:
      - cmd: railoxide-forwarder
