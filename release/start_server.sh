#!/bin/bash
cd /home/work/santachi/ppyoloe/
gunicorn -w 1 -b 0.0.0.0:19010 --timeout 300 main_remote:app
