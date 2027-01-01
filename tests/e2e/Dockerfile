# Manage E2E image: Debian 13 with systemd as PID 1, plus an unprivileged user with a
# password. Built by tests/e2e/run.sh; tools and tests are mounted at run time, not copied.
FROM docker.io/library/debian:trixie-slim

ENV container=oci \
    DEBIAN_FRONTEND=noninteractive \
    LANG=C.UTF-8

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      systemd systemd-sysv \
      dbus \
      sudo \
      vim \
      fontconfig \
      curl ca-certificates \
      iproute2 procps \
 && rm -rf /usr/share/doc /var/cache/debconf/* \
 && apt-get clean \
 && rm -rf /var/lib/apt/lists/* /var/log/* /tmp/* /var/tmp/*

# Drop console getty units that are useless without a tty, and
# skip kernel module loading (no /lib/modules or CAP_SYS_MODULE inside a container).
RUN ln -sf /dev/null /etc/systemd/system/getty@tty1.service \
 && ln -sf /dev/null /etc/systemd/system/console-getty.service \
 && ln -sf /dev/null /etc/systemd/system/systemd-modules-load.service

# uid 1000 matches a typical desktop user; _results is copied out by the harness, so
# ownership stays with whoever runs run.sh. The sudo group is what Debian's sudoers grants;
# without it sudo refuses before even asking for the password.
#
# Deliberately no /etc/sudoers.d entry: the tapes exercise the real sudo prompt. The
# password is `true`, which doubles as a harmless shell command: a tape waits for either
# the prompt or the success line and then types `true`, so it also runs with
# `run.sh --root`, where Privilege::Root never prompts. The container is disposable.
RUN useradd --create-home --shell /bin/bash --uid 1000 --groups sudo tester \
 && echo 'tester:true' | chpasswd

STOPSIGNAL SIGRTMIN+3
CMD ["/lib/systemd/systemd"]
