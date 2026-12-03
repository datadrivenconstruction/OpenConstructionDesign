# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t2','empty.ddc')
R=[('01 Open office',[[0,0],[16,0],[16,20],[0,20]]),('02 Meeting',[[16,0],[25,0],[25,8],[16,8]]),('03 WC',[[16,8],[25,8],[25,14],[16,14]]),('04 Plant',[[16,14],[25,14],[25,20],[16,20]])]
p.call('author_scene',dict(title='Office',levels=[dict(name='Level 1',elevation=0.0,height=3.0,mode='merge')],rooms=[dict(name=n,level='Level 1',polygon=g) for n,g in R]),show=150)
p.call('create_elements',dict(title='Ceilings',cat='ceiling',items=[dict(level=1,polygon=g,height=2.6) for n,g in R[:3]]),show=700)
p.call('place_fixtures',dict(title='AHU',level=1,items=[dict(family='Air Handling Unit',type='3000x1400',at=[20,17])]),show=400)
p.call('place_fixtures',dict(title='Diffusers',level=1,items=[dict(family='Supply Diffuser',type='600x600',at=[x,y,2.6],flow=500) for x in (4,12) for y in (4,10,16)]),show=500)
p.call('place_fixtures',dict(title='Grilles',level=1,items=[dict(family='Exhaust Grille',type='400x400',at=[x,y,2.6],flow=500) for x,y in ((8,7),(8,14),(20,11))]),show=500)
p.call('query_elements',{'filter':'ceiling'},show=300); p.call('query_elements',{'filter':'comp'},show=500)
