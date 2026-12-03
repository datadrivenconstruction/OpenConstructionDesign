# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
F=0.3048
p=P('t8','empty.ddc')
R=[('01 Open office',[[0,0],[52,0],[52,66],[0,66]]),('02 Plant',[[52,0],[82,0],[82,66],[52,66]])]
p.call('author_scene',dict(title='Office ft',levels=[dict(name='Level 1',elevation=0.0,height=14*F,mode='merge')],rooms=[dict(name=n,level='Level 1',polygon=[[x*F,y*F] for x,y in g]) for n,g in R]),show=80)
p.call('author_scene',dict(title='Units',units='imperial',levels=[dict(name='Level 1')]),show=250)
p.call('elem_set',dict(title='Units',ref='project:1',name='units',value='imperial'),show=250)
p.call('place_fixtures',dict(title='AHU',level=1,items=[dict(family='Air Handling Unit',type='118x55 in',at=[66*F,33*F])]),show=200)
p.call('place_fixtures',dict(title='Diff',level=1,items=[dict(family='Supply Diffuser',type='24x24 in',at=[x*F,y*F,9*F]) for x in (13,39) for y in (13,33,53)]),show=200)
p.call('place_fixtures',dict(title='Text',level=1,items=[dict(family='Supply Diffuser',type='24x24 in',at=["13'-0\"","13'-0\""])]),show=200)
p.call('place_fixtures',dict(title='Grilles',level=1,items=[dict(family='Exhaust Grille',type='16x16 in',at=[26*F,y*F,9*F]) for y in (23,43)]),show=200)
p.call('route_mep',dict(title='SA',kind='supply_air',level=1,system='Supply air',shape='rect',friction_pa_m=0.8,**{'from':{'port':'comp:1/Supply'}},to=[f'comp:{i}/Air' for i in range(2,8)]),show=250)
p.call('route_mep',dict(title='RA',kind='return_air',level=1,system='Return air',shape='rect',friction_pa_m=0.8,**{'from':{'port':'comp:1/Return'}},to=['comp:8/Air','comp:9/Air']),show=250)
p.call('get_context',{},show=0); print('units',p.last['result'].get('units'))
p.call('elem_set',dict(title='w',ref='mep:2',name='width',value='14"'),show=250)
p.call('elem_set',dict(title='w',ref='mep:2',name='width',value='14 in'),show=250)
import sqlite3
c=sqlite3.connect('t8.ddc')
print(sorted(set((r[0],round(r[1]/0.0254,2),round(r[2]/0.0254,2)) for r in c.execute('select shape,w,h from mep_run'))))
